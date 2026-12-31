//! Joplin chrome added on top of the upstream markdown editor:
//!
//! - The slash (`/`) menu for inserting blocks.
//! - A gutter beside the hovered top-level block with a `+` button (opens
//!   Crepe's block menu: text / list / insert groups) and a drag handle
//!   (click selects the block, drag reorders it through the existing
//!   top-level block drag).
//! - A `Copy` button on the hovered code block.
//! - Image blocks: a paragraph holding one image atom is presented as a
//!   block with its image, an editable caption (the alt text) and an
//!   upload / replace button. The Markdown stays `![alt](url)`.
//!
//! (Typora-style backtick pairing lives in `state.rs`, next to the other
//! input rules.)

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Entity, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, Point, SharedString, SharedUri,
    StatefulInteractiveElement, Styled, TextAlign, TextRun, Window, anchored, deferred, div, fill,
    point, px, rgb, size,
};
use gpui_kit::base::text::editor_host::ImageNode;
use gpui_kit::component::ActiveTheme as _;

use super::{
    command::{CommandError, EditorCommand},
    frame::LeafGeom,
    id::BlockId,
    inline::{ATOM_LEN, InlineAtom, InlineText},
    kind::{BlockKind, BlockKindData},
    position::BlockPosition,
    selection::BlockSelection,
    state::{
        BlockEditorEvent, BlockEditorState, SlashAccept, SlashClose, SlashNext, SlashPrev,
    },
    step::DetachedBlock,
    transaction::EditOrigin,
};

/// Side of the gutter buttons (`+` and the drag handle).
const GUTTER_BTN: f32 = 20.;
/// `+` sits this far left of the block's left edge.
const PLUS_OFFSET: f32 = 66.;
/// The drag handle sits between the `+` and the block edge: its anchor is
/// `HANDLE_OFFSET` left of the block, leaving a 24px gap between the 20px
/// button and the text.
const HANDLE_OFFSET: f32 = 44.;
/// Pointer reach left of a block that still counts as hovering it: the `+`
/// button's left edge plus a small margin.
pub(crate) const HOVER_REACH: f32 = PLUS_OFFSET + 10.;
/// Vertical slop around a block row that still counts as hovering it.
pub(crate) const HOVER_SLOP: f32 = 2.;

/// The window-space area in which the pointer hovers blocks laid out inside
/// `bounds`: the block area plus the left gutter controls and the row slop
/// that `top_block_at` accepts.
pub(crate) fn hover_region(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(bounds.left() - px(HOVER_REACH), bounds.top() - px(HOVER_SLOP)),
        size(
            bounds.size.width + px(HOVER_REACH),
            bounds.size.height + px(HOVER_SLOP * 2.),
        ),
    )
}

/// Drag-handle dot grid: 2 columns × 3 rows of `HANDLE_DOT` dots, spaced
/// `HANDLE_DOT_GAP` apart. Its total height is also the `+` icon's height.
const HANDLE_DOT: f32 = 2.5;
const HANDLE_DOT_GAP: f32 = 1.;
const HANDLE_DOTS_H: f32 = 3. * HANDLE_DOT + 2. * HANDLE_DOT_GAP;
/// Stroke thickness of the gutter `+` icon.
const PLUS_STROKE: f32 = 1.5;

/// Top padding inside every code block (kept in sync with `joplin-gpui`'s
/// `markdown_text_style`). Corner controls float over the block instead of
/// reserving a row, so this is just the normal code padding. The block's 1px
/// border sits outside it.
const CODE_PAD_TOP: f32 = 12.;
/// Left padding inside a code block (reserves room for the line numbers).
const CODE_PAD_LEFT: f32 = 44.;
/// Bottom padding inside a code block.
const CODE_PAD_BOTTOM: f32 = 14.;
/// Width of the code block's border stroke.
const CODE_BORDER: f32 = 1.;
/// Corner control metrics shared by the language dropdown and Copy button.
const CODE_CTRL_H: f32 = 22.;
const CODE_CTRL_TOP: f32 = 6.;
const CODE_CTRL_RIGHT: f32 = 8.;
const CODE_CTRL_GAP: f32 = 6.;
const CODE_COPY_W: f32 = 46.;

// ------------------------------------------------------ code language menu

/// The open code-language dropdown.
#[derive(Clone, Debug)]
pub(crate) struct CodeLangMenu {
    pub(crate) block: BlockId,
    /// Window point the list hangs from (just below the language button).
    pub(crate) at: Point<Pixels>,
}

struct CodeLanguage {
    label: &'static str,
    /// Fence token; empty means plain text (no language).
    token: &'static str,
}

const CODE_LANGUAGES: &[CodeLanguage] = &[
    CodeLanguage { label: "Text", token: "" },
    CodeLanguage { label: "Bash", token: "bash" },
    CodeLanguage { label: "C", token: "c" },
    CodeLanguage { label: "C#", token: "csharp" },
    CodeLanguage { label: "C++", token: "cpp" },
    CodeLanguage { label: "CSS", token: "css" },
    CodeLanguage { label: "Dart", token: "dart" },
    CodeLanguage { label: "Diff", token: "diff" },
    CodeLanguage { label: "Dockerfile", token: "dockerfile" },
    CodeLanguage { label: "Go", token: "go" },
    CodeLanguage { label: "HTML", token: "html" },
    CodeLanguage { label: "Java", token: "java" },
    CodeLanguage { label: "JavaScript", token: "javascript" },
    CodeLanguage { label: "JSON", token: "json" },
    CodeLanguage { label: "Kotlin", token: "kotlin" },
    CodeLanguage { label: "LaTeX", token: "latex" },
    CodeLanguage { label: "Lua", token: "lua" },
    CodeLanguage { label: "Markdown", token: "markdown" },
    CodeLanguage { label: "Perl", token: "perl" },
    CodeLanguage { label: "PHP", token: "php" },
    CodeLanguage { label: "Python", token: "python" },
    CodeLanguage { label: "Ruby", token: "ruby" },
    CodeLanguage { label: "Rust", token: "rust" },
    CodeLanguage { label: "SQL", token: "sql" },
    CodeLanguage { label: "Swift", token: "swift" },
    CodeLanguage { label: "TypeScript", token: "typescript" },
    CodeLanguage { label: "XML", token: "xml" },
    CodeLanguage { label: "YAML", token: "yaml" },
];

/// The label shown on a code block's language button.
fn code_language_label(lang: Option<&str>) -> String {
    let Some(lang) = lang.map(str::trim).filter(|l| !l.is_empty()) else {
        return "Text".to_string();
    };
    if lang.eq_ignore_ascii_case("text")
        || lang.eq_ignore_ascii_case("plain")
        || lang.eq_ignore_ascii_case("plaintext")
    {
        return "Text".to_string();
    }
    CODE_LANGUAGES
        .iter()
        .find(|l| !l.token.is_empty() && l.token.eq_ignore_ascii_case(lang))
        .map(|l| l.label.to_string())
        .unwrap_or_else(|| lang.to_string())
}

/// Width of the language button for `label` (12px semibold text, padding,
/// chevron).
fn code_lang_button_width(label: &str) -> f32 {
    label.chars().count() as f32 * 6.8 + 28.
}

// ---------------------------------------------------------------- slash menu

/// The open slash menu.
#[derive(Clone, Debug)]
pub(crate) struct SlashMenu {
    pub(crate) block: BlockId,
    /// Text typed after the `/` (lowercased, never contains whitespace).
    pub(crate) query: String,
    pub(crate) selected: usize,
    /// Window point the menu hangs from (below the caret).
    pub(crate) at: Point<Pixels>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SlashItem {
    Text,
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    Heading5,
    Heading6,
    Quote,
    Rule,
    BulletList,
    OrderedList,
    TaskList,
    Image,
    Code,
    Table,
}

impl SlashItem {
    /// Every item in the order of Crepe's block menu (the `/` menu lists
    /// them in the same order before filtering).
    const ALL: [SlashItem; 15] = [
        SlashItem::Text,
        SlashItem::Heading1,
        SlashItem::Heading2,
        SlashItem::Heading3,
        SlashItem::Heading4,
        SlashItem::Heading5,
        SlashItem::Heading6,
        SlashItem::Quote,
        SlashItem::Rule,
        SlashItem::BulletList,
        SlashItem::OrderedList,
        SlashItem::TaskList,
        SlashItem::Image,
        SlashItem::Code,
        SlashItem::Table,
    ];

    fn label(self) -> &'static str {
        match self {
            SlashItem::Text => "正文",
            SlashItem::Heading1 => "标题 1",
            SlashItem::Heading2 => "标题 2",
            SlashItem::Heading3 => "标题 3",
            SlashItem::Heading4 => "标题 4",
            SlashItem::Heading5 => "标题 5",
            SlashItem::Heading6 => "标题 6",
            SlashItem::Quote => "引用",
            SlashItem::Rule => "分割线",
            SlashItem::BulletList => "无序列表",
            SlashItem::OrderedList => "有序列表",
            SlashItem::TaskList => "任务列表",
            SlashItem::Image => "图片",
            SlashItem::Code => "代码块",
            SlashItem::Table => "表格",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            SlashItem::Text => "Text",
            SlashItem::Heading1 => "H1",
            SlashItem::Heading2 => "H2",
            SlashItem::Heading3 => "H3",
            SlashItem::Heading4 => "H4",
            SlashItem::Heading5 => "H5",
            SlashItem::Heading6 => "H6",
            SlashItem::BulletList => "•",
            SlashItem::OrderedList => "1.",
            SlashItem::TaskList => "☑",
            SlashItem::Quote => ">",
            SlashItem::Code => "</>",
            SlashItem::Rule => "—",
            SlashItem::Table => "▦",
            SlashItem::Image => "🖼",
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            SlashItem::Text => "正文 文本 段落 text paragraph p",
            SlashItem::Heading1 => "标题1 一级标题 h1 heading 1",
            SlashItem::Heading2 => "标题2 二级标题 h2 heading 2",
            SlashItem::Heading3 => "标题3 三级标题 h3 heading 3",
            SlashItem::Heading4 => "标题4 四级标题 h4 heading 4",
            SlashItem::Heading5 => "标题5 五级标题 h5 heading 5",
            SlashItem::Heading6 => "标题6 六级标题 h6 heading 6",
            SlashItem::BulletList => "无序列表 列表 项目符号 bullet list ul -",
            SlashItem::OrderedList => "有序列表 编号列表 列表 ordered list ol 1.",
            SlashItem::TaskList => "待办 待办列表 任务 任务列表 清单 todo task checkbox",
            SlashItem::Quote => "引用 引用块 quote blockquote",
            SlashItem::Code => "代码块 代码 code block codeblock",
            SlashItem::Rule => "分割线 分隔线 横线 hr divider rule",
            SlashItem::Table => "表格 table grid",
            SlashItem::Image => "图片 图像 上传 image img picture",
        }
    }

    fn heading_level(self) -> Option<u8> {
        match self {
            SlashItem::Heading1 => Some(1),
            SlashItem::Heading2 => Some(2),
            SlashItem::Heading3 => Some(3),
            SlashItem::Heading4 => Some(4),
            SlashItem::Heading5 => Some(5),
            SlashItem::Heading6 => Some(6),
            _ => None,
        }
    }

    fn matches(self, query: &str) -> bool {
        query.is_empty() || self.keywords().contains(query) || self.label().contains(query)
    }
}

fn slash_items(query: &str) -> Vec<SlashItem> {
    let query = query.trim().to_lowercase();
    SlashItem::ALL
        .into_iter()
        .filter(|item| item.matches(&query))
        .collect()
}

// ------------------------------------------------------------------ plus menu

/// The block menu opened by the gutter `+`: Crepe's text / list / insert
/// groups, in that order (the tab bar jumps to each group).
pub(crate) const PLUS_GROUPS: &[(&str, &[SlashItem])] = &[
    (
        "文本",
        &[
            SlashItem::Text,
            SlashItem::Heading1,
            SlashItem::Heading2,
            SlashItem::Heading3,
            SlashItem::Heading4,
            SlashItem::Heading5,
            SlashItem::Heading6,
            SlashItem::Quote,
            SlashItem::Rule,
        ],
    ),
    (
        "列表",
        &[
            SlashItem::BulletList,
            SlashItem::OrderedList,
            SlashItem::TaskList,
        ],
    ),
    (
        "插入",
        &[SlashItem::Image, SlashItem::Code, SlashItem::Table],
    ),
];

/// Plus-menu row metrics. They are fixed so a tab click / keyboard move can
/// scroll the list to a known row without measuring.
const PLUS_MENU_W: f32 = 224.;
/// Height of the tab bar above the scrollable list.
const PLUS_TAB_BAR_H: f32 = 44.;
/// Visible height of the scrollable list (fits the whole 文本 group plus a
/// hint of the next group's divider).
const PLUS_LIST_H: f32 = 344.;
/// Height of one row.
const PLUS_ITEM_H: f32 = 36.;
/// Height of a group heading (divider + label) between groups.
const PLUS_GROUP_H: f32 = 32.;
/// Padding around the list content.
const PLUS_LIST_PAD: f32 = 6.;

/// The open `+` block menu.
pub(crate) struct PlusMenu {
    /// The block a chosen type is inserted after (the hovered item / block).
    pub(crate) target: BlockId,
    /// Window point of the panel's top-left corner.
    pub(crate) at: Point<Pixels>,
    /// Active group tab (index into [`PLUS_GROUPS`]).
    pub(crate) tab: usize,
    /// Highlighted row (index into [`plus_items`]).
    pub(crate) selected: usize,
    /// Scroll state of the row list.
    pub(crate) scroll: gpui::ScrollHandle,
}

fn plus_items() -> impl Iterator<Item = SlashItem> {
    PLUS_GROUPS
        .iter()
        .flat_map(|(_, items)| items.iter().copied())
}

fn plus_item_count() -> usize {
    PLUS_GROUPS.iter().map(|(_, items)| items.len()).sum()
}

/// Index of the first row of `group` in [`plus_items`] order.
fn plus_group_first(group: usize) -> usize {
    PLUS_GROUPS[..group].iter().map(|(_, items)| items.len()).sum()
}

/// Group tab owning row `index`.
fn plus_item_group(index: usize) -> usize {
    let mut base = 0;
    for (group, (_, items)) in PLUS_GROUPS.iter().enumerate() {
        if index < base + items.len() {
            return group;
        }
        base += items.len();
    }
    PLUS_GROUPS.len() - 1
}

/// Panel-relative top of row `index`.
fn plus_item_top(index: usize) -> f32 {
    let mut y = PLUS_TAB_BAR_H + PLUS_LIST_PAD;
    let mut remaining = index;
    for (group, (_, items)) in PLUS_GROUPS.iter().enumerate() {
        if group > 0 {
            y += PLUS_GROUP_H;
        }
        if remaining < items.len() {
            return y + remaining as f32 * PLUS_ITEM_H;
        }
        remaining -= items.len();
        y += items.len() as f32 * PLUS_ITEM_H;
    }
    y
}

/// List scroll offset that puts `group`'s heading at the top.
fn plus_group_scroll(group: usize) -> f32 {
    let mut y = PLUS_LIST_PAD;
    for (g, (_, items)) in PLUS_GROUPS.iter().enumerate() {
        if g == group {
            return y;
        }
        if g > 0 {
            y += PLUS_GROUP_H;
        }
        y += items.len() as f32 * PLUS_ITEM_H;
    }
    y
}

/// Maximum scroll offset of the list content.
fn plus_max_scroll() -> f32 {
    let content: f32 = PLUS_GROUPS
        .iter()
        .map(|(_, items)| items.len() as f32 * PLUS_ITEM_H)
        .sum::<f32>()
        + PLUS_GROUPS.len().saturating_sub(1) as f32 * PLUS_GROUP_H
        + 2. * PLUS_LIST_PAD;
    (content - PLUS_LIST_H).max(0.)
}

/// A monochrome glyph for a block type (Crepe's block-menu icons, drawn
/// without extra SVG assets).
fn block_icon(item: SlashItem, color: Hsla) -> AnyElement {
    let bar = |w: f32| -> AnyElement {
        div()
            .w(px(w))
            .h(px(2.))
            .rounded(px(1.))
            .bg(color)
            .into_any_element()
    };
    if let Some(level) = item.heading_level() {
        return div()
            .w(px(18.))
            .h(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .border_color(color)
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child(level.to_string())
            .into_any_element();
    }
    match item {
        SlashItem::Text => div()
            .text_size(px(15.))
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(color)
            .child("T")
            .into_any_element(),
        SlashItem::Quote => div()
            .text_size(px(15.))
            .text_color(color)
            .child("❝")
            .into_any_element(),
        SlashItem::Rule => div()
            .w(px(18.))
            .flex()
            .justify_center()
            .child(bar(16.))
            .into_any_element(),
        SlashItem::BulletList => div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .children((0..3).map(|_| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .child(
                        div()
                            .w(px(4.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(color),
                    )
                    .child(bar(12.))
                    .into_any_element()
            }))
            .into_any_element(),
        SlashItem::OrderedList => div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .children((1..=3).map(|n| {
                div()
                    .h(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .w(px(6.))
                            .text_size(px(6.))
                            .line_height(px(6.))
                            .text_color(color)
                            .child(n.to_string()),
                    )
                    .child(bar(11.))
                    .into_any_element()
            }))
            .into_any_element(),
        SlashItem::TaskList => {
            let check = |checked: bool| -> AnyElement {
                div()
                    .w(px(9.))
                    .h(px(9.))
                    .rounded(px(2.))
                    .border_1()
                    .border_color(color)
                    .when(checked, |this| this.bg(color))
                    .into_any_element()
            };
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .child(check(true))
                        .child(bar(11.)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .child(check(false))
                        .child(bar(9.)),
                )
                .into_any_element()
        }
        SlashItem::Image => div()
            .w(px(18.))
            .h(px(15.))
            .rounded(px(2.))
            .border_1()
            .border_color(color)
            .flex()
            .items_start()
            .justify_end()
            .p(px(2.))
            .child(div().w(px(4.)).h(px(4.)).rounded(px(2.)).bg(color))
            .into_any_element(),
        SlashItem::Code => div()
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(color)
            .child("</>")
            .into_any_element(),
        SlashItem::Table => div()
            .w(px(17.))
            .h(px(15.))
            .rounded(px(2.))
            .border_1()
            .border_color(color)
            .flex()
            .flex_col()
            .justify_around()
            .px(px(2.))
            .child(bar(13.))
            .child(bar(13.))
            .into_any_element(),
        SlashItem::Heading1
        | SlashItem::Heading2
        | SlashItem::Heading3
        | SlashItem::Heading4
        | SlashItem::Heading5
        | SlashItem::Heading6 => unreachable!("headings handled above"),
    }
}

impl BlockEditorState {
    /// Open (or, when already open for `target`, close) the gutter `+` menu,
    /// anchored at window point `at`.
    pub(crate) fn toggle_plus_menu(
        &mut self,
        target: BlockId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.is_readonly() {
            return;
        }
        if self
            .plus_menu
            .as_ref()
            .is_some_and(|menu| menu.target == target)
        {
            self.plus_menu = None;
        } else {
            self.slash_menu = None;
            self.code_lang_menu = None;
            self.plus_menu = Some(PlusMenu {
                target,
                at,
                tab: 0,
                selected: 0,
                scroll: gpui::ScrollHandle::new(),
            });
        }
        cx.notify();
    }

    pub(crate) fn close_plus_menu(&mut self, cx: &mut Context<Self>) {
        if self.plus_menu.take().is_some() {
            cx.notify();
        }
    }

    /// Jump to a tab: scroll its heading to the top and highlight its first
    /// row.
    pub(crate) fn set_plus_tab(&mut self, tab: usize, cx: &mut Context<Self>) {
        if tab >= PLUS_GROUPS.len() {
            return;
        }
        let Some(menu) = self.plus_menu.as_mut() else {
            return;
        };
        menu.tab = tab;
        menu.selected = plus_group_first(tab);
        let offset = plus_group_scroll(tab).min(plus_max_scroll());
        menu.scroll.set_offset(point(px(0.), px(-offset)));
        cx.notify();
    }

    /// Move the highlighted row by `delta` (wrapping), keeping it in view and
    /// switching the tab to its group.
    fn move_plus_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu) = self.plus_menu.as_mut() else {
            return;
        };
        let count = plus_item_count();
        if count == 0 {
            return;
        }
        let next = (menu.selected as isize + delta).rem_euclid(count as isize) as usize;
        menu.selected = next;
        menu.tab = plus_item_group(next);
        let top = plus_item_top(next);
        let view_top = -f32::from(menu.scroll.offset().y);
        if top < view_top {
            menu.scroll.set_offset(point(px(0.), px(-top)));
        } else if top + PLUS_ITEM_H > view_top + PLUS_LIST_H {
            let offset = (top + PLUS_ITEM_H - PLUS_LIST_H).min(plus_max_scroll());
            menu.scroll.set_offset(point(px(0.), px(-offset)));
        }
        cx.notify();
    }

    /// Pick `item` from the open `+` menu: close it and insert the block.
    pub(crate) fn accept_plus(&mut self, item: SlashItem, cx: &mut Context<Self>) {
        let Some(menu) = self.plus_menu.take() else {
            return;
        };
        self.insert_block_after(menu.target, item, cx);
    }

    /// Convert the caret's empty paragraph into `item`'s block type (the
    /// `+` menu's choice, after its new paragraph was inserted).
    fn convert_new_block(&mut self, item: SlashItem, cx: &mut Context<Self>) {
        if matches!(item, SlashItem::Image) {
            self.model.break_coalescing();
            self.after_edit(EditOrigin::Command("plus_image"), cx);
            cx.emit(BlockEditorEvent::InsertImageRequested);
            return;
        }
        self.model.history.begin_transaction();
        let name = if let Some(level) = item.heading_level() {
            let _ = self
                .model
                .run(EditorCommand::SetBlockKind(BlockKind::Heading { level }));
            "plus_heading"
        } else {
            match item {
                SlashItem::Quote => {
                    let _ = self.model.wrap_in_blockquote();
                    "plus_quote"
                }
                SlashItem::Rule => "plus_rule",
                SlashItem::BulletList => {
                    let _ = self.model.run(EditorCommand::ToggleList { ordered: false });
                    "plus_bullet_list"
                }
                SlashItem::OrderedList => {
                    let _ = self.model.run(EditorCommand::ToggleList { ordered: true });
                    "plus_ordered_list"
                }
                SlashItem::TaskList => {
                    let _ = self.model.run(EditorCommand::ToggleTask);
                    "plus_task_list"
                }
                SlashItem::Code => {
                    let _ = self.model.run(EditorCommand::SetCodeBlock { lang: None });
                    "plus_code"
                }
                SlashItem::Table => {
                    let _ = self
                        .model
                        .run(EditorCommand::InsertTable { rows: 3, cols: 3 });
                    "plus_table"
                }
                _ => unreachable!("text and image are handled by the caller"),
            }
        };
        self.model.history.commit_transaction();
        if matches!(item, SlashItem::Rule) {
            let _ = self.model.paragraph_to_rule();
        }
        self.model.break_coalescing();
        self.after_edit(EditOrigin::Command(name), cx);
    }
}

impl BlockEditorState {
    /// Recompute the slash menu from the document after typing. Called from
    /// `replace_text_in_range` (after the edit cleared the previous menu).
    pub(crate) fn sync_slash_menu(&mut self, cx: &mut Context<Self>) {
        if self.is_readonly() {
            self.close_slash_menu(cx);
            return;
        }
        let Some(caret) = self.model.caret() else {
            self.close_slash_menu(cx);
            return;
        };
        let collapsed = matches!(
            self.model.selection(),
            BlockSelection::Text { anchor, head } if anchor == head
        );
        let Some(kind) = self.model.doc.kind(caret.block) else {
            self.close_slash_menu(cx);
            return;
        };
        let Some(text) = self.model.doc.leaf_text(caret.block) else {
            self.close_slash_menu(cx);
            return;
        };
        let query = text.strip_prefix('/').map(str::to_lowercase);
        let eligible = collapsed
            && matches!(kind, BlockKindData::Paragraph)
            && caret.offset == text.len()
            && query
                .as_ref()
                .is_some_and(|q| !q.chars().any(char::is_whitespace));
        let Some(query) = query.filter(|_| eligible) else {
            self.close_slash_menu(cx);
            return;
        };
        let Some(at) = self.slash_anchor(caret) else {
            self.close_slash_menu(cx);
            return;
        };
        let changed = match &self.slash_menu {
            Some(menu) => menu.block != caret.block || menu.query != query,
            None => true,
        };
        if changed {
            let selected = self
                .slash_menu
                .as_ref()
                .filter(|m| m.block == caret.block)
                .map_or(0, |m| m.selected.min(slash_items(&query).len().saturating_sub(1)));
            self.slash_menu = Some(SlashMenu {
                block: caret.block,
                query,
                selected,
                at,
            });
            cx.notify();
        }
    }

    fn slash_anchor(&self, caret: BlockPosition) -> Option<Point<Pixels>> {
        let frame = self.frame.borrow();
        if let Some(b) = frame.caret_bounds(caret, px(1.)) {
            return Some(point(b.left(), b.bottom() + px(6.)));
        }
        let leaf = frame.leaf(caret.block)?;
        let b = leaf.bounds();
        Some(point(b.left(), b.bottom() + px(6.)))
    }

    pub(crate) fn close_slash_menu(&mut self, cx: &mut Context<Self>) {
        if self.slash_menu.take().is_some() {
            cx.notify();
        }
    }

    fn move_slash_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu) = self.slash_menu.clone() else {
            return;
        };
        let count = slash_items(&menu.query).len();
        if count == 0 {
            return;
        }
        let cur = menu.selected as isize;
        let next = (cur + delta).rem_euclid(count as isize) as usize;
        if let Some(menu) = self.slash_menu.as_mut() {
            menu.selected = next;
            cx.notify();
        }
    }

    pub(crate) fn on_slash_prev(&mut self, _: &SlashPrev, _: &mut Window, cx: &mut Context<Self>) {
        if self.plus_menu.is_some() {
            self.move_plus_selection(-1, cx);
        } else {
            self.move_slash_selection(-1, cx);
        }
    }

    pub(crate) fn on_slash_next(&mut self, _: &SlashNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.plus_menu.is_some() {
            self.move_plus_selection(1, cx);
        } else {
            self.move_slash_selection(1, cx);
        }
    }

    pub(crate) fn on_slash_close(&mut self, _: &SlashClose, _: &mut Window, cx: &mut Context<Self>) {
        self.slash_menu = None;
        self.plus_menu = None;
        cx.notify();
    }

    pub(crate) fn on_slash_accept(
        &mut self,
        _: &SlashAccept,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = self.plus_menu.as_ref() {
            let selected = menu.selected;
            if let Some(item) = plus_items().nth(selected) {
                self.accept_plus(item, cx);
            } else {
                self.close_plus_menu(cx);
            }
            return;
        }
        let Some(menu) = self.slash_menu.clone() else {
            return;
        };
        let items = slash_items(&menu.query);
        if let Some(item) = items.get(menu.selected).copied() {
            self.accept_slash(menu.block, item, cx);
        } else {
            self.close_slash_menu(cx);
        }
    }

    /// Replace the `/query` paragraph with the chosen block.
    pub(crate) fn accept_slash(&mut self, block: BlockId, item: SlashItem, cx: &mut Context<Self>) {
        if self.is_readonly() {
            return;
        }
        self.slash_menu = None;
        if !matches!(self.model.doc.kind(block), Some(BlockKindData::Paragraph)) {
            cx.notify();
            return;
        }
        let len = self.model.doc.leaf_len(block).unwrap_or(0);
        self.end_composition();
        self.model.break_coalescing();
        self.model.history.begin_transaction();
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: BlockPosition::new(block, 0),
            head: BlockPosition::new(block, len),
        });
        let _ = self.model.delete(false);
        if matches!(item, SlashItem::Image) {
            self.model.history.commit_transaction();
            self.model.break_coalescing();
            self.after_edit(EditOrigin::Command("slash_image"), cx);
            cx.emit(BlockEditorEvent::InsertImageRequested);
            return;
        }
        let name = if let Some(level) = item.heading_level() {
            let _ = self
                .model
                .run(EditorCommand::SetBlockKind(BlockKind::Heading { level }));
            "slash_heading"
        } else {
            match item {
                SlashItem::Text => "slash_text",
                SlashItem::BulletList => {
                    let _ = self.model.run(EditorCommand::ToggleList { ordered: false });
                    "slash_bullet_list"
                }
                SlashItem::OrderedList => {
                    let _ = self.model.run(EditorCommand::ToggleList { ordered: true });
                    "slash_ordered_list"
                }
                SlashItem::TaskList => {
                    let _ = self.model.run(EditorCommand::ToggleTask);
                    "slash_task_list"
                }
                SlashItem::Quote => {
                    let _ = self.model.wrap_in_blockquote();
                    "slash_quote"
                }
                SlashItem::Code => {
                    let _ = self.model.run(EditorCommand::SetCodeBlock { lang: None });
                    "slash_code"
                }
                SlashItem::Table => {
                    let _ = self
                        .model
                        .run(EditorCommand::InsertTable { rows: 3, cols: 3 });
                    "slash_table"
                }
                SlashItem::Rule => "slash_rule",
                SlashItem::Image => unreachable!(),
                _ => unreachable!(),
            }
        };
        self.model.history.commit_transaction();
        if matches!(item, SlashItem::Rule) {
            let _ = self.model.paragraph_to_rule();
        }
        self.model.break_coalescing();
        self.after_edit(EditOrigin::Command(name), cx);
    }
}

// ------------------------------------------------------------- block gutter

impl BlockEditorState {
    /// The laid-out bounds of a top-level block (union of its leaves).
    pub(crate) fn block_bounds(&self, block: BlockId) -> Option<Bounds<Pixels>> {
        let frame = self.frame.borrow();
        let mut out: Option<Bounds<Pixels>> = None;
        for leaf in &frame.leaves {
            let path = self.model.doc.path(leaf.info.block);
            if path.get(1) == Some(&block) {
                let b = leaf.layout_bounds();
                out = Some(match out {
                    Some(o) => o.union(&b),
                    None => b,
                });
            }
        }
        out
    }

    /// Painted bounds of a node selection (`BlockSelection::Blocks`): the
    /// union of its leaves, with code blocks expanded to their full box
    /// (padding, border and line-number gutter) instead of just their text.
    pub(crate) fn selected_block_bounds(&self) -> Option<Bounds<Pixels>> {
        let (parent, range) = self.model.selected_blocks()?;
        let doc = &self.model.doc;
        let ids = doc.children(parent).get(range)?.to_vec();
        let frame = self.frame.borrow();
        let content_right = frame.content.map(|c| c.right());
        frame
            .leaves
            .iter()
            .filter(|leaf| {
                let path = doc.path(leaf.info.block);
                ids.iter()
                    .any(|id| *id == leaf.info.block || path.contains(id))
            })
            .map(|leaf| Self::block_box_bounds(leaf, doc.kind(leaf.info.block), content_right))
            .reduce(|a, b| a.union(&b))
    }

    /// Top-level block under `at`, plus the child block inside it (a list
    /// item, a quote's paragraph, …) nearest to `at`; the gutter buttons hang
    /// from that child so a long list scrolled part-way down still has its
    /// handle beside the hovered item instead of at the list's off-screen top.
    fn top_block_at(&self, at: Point<Pixels>) -> Option<(BlockId, BlockId)> {
        let frame = self.frame.borrow();
        let mut best: Option<(BlockId, Pixels)> = None;
        let mut seen: Vec<BlockId> = Vec::new();
        for leaf in &frame.leaves {
            let path = self.model.doc.path(leaf.info.block);
            let Some(top) = path.get(1).copied() else {
                continue;
            };
            if seen.contains(&top) {
                continue;
            }
            seen.push(top);
            let Some(b) = self.block_bounds_borrowed(&frame, top) else {
                continue;
            };
            if at.x >= b.left() - px(HOVER_REACH)
                && at.x <= b.right()
                && at.y >= b.top() - px(HOVER_SLOP)
                && at.y <= b.bottom() + px(HOVER_SLOP)
            {
                let dist = (at.y - (b.top() + px(10.))).abs();
                if best.is_none_or(|(_, d)| dist < d) {
                    best = Some((top, dist));
                }
            }
        }
        let (top, _) = best?;
        let anchor = self.anchor_block_at(&frame, top, at);
        Some((top, anchor))
    }

    /// The direct child of `top` whose leaves are nearest `at` vertically,
    /// or `top` itself when it has no nested laid-out children.
    fn anchor_block_at(
        &self,
        frame: &super::frame::FrameLayout,
        top: BlockId,
        at: Point<Pixels>,
    ) -> BlockId {
        let mut best: Option<(BlockId, Pixels)> = None;
        for leaf in &frame.leaves {
            let path = self.model.doc.path(leaf.info.block);
            if path.get(1) != Some(&top) {
                continue;
            }
            let Some(child) = path.get(2).copied() else {
                continue;
            };
            let b = leaf.bounds();
            let d = if at.y < b.top() {
                b.top() - at.y
            } else if at.y > b.bottom() {
                at.y - b.bottom()
            } else {
                px(0.)
            };
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((child, d));
            }
        }
        best.map(|(child, _)| child).unwrap_or(top)
    }

    /// Laid-out bounds of `anchor` (a child of top-level `top`); falls back
    /// to the whole top-level block when the child has no leaves of its own.
    fn anchor_bounds(&self, top: BlockId, anchor: BlockId) -> Option<Bounds<Pixels>> {
        let frame = self.frame.borrow();
        let mut out: Option<Bounds<Pixels>> = None;
        for leaf in &frame.leaves {
            let path = self.model.doc.path(leaf.info.block);
            if path.get(1) != Some(&top) {
                continue;
            }
            if leaf.info.block == anchor || path.get(2) == Some(&anchor) {
                let b = leaf.layout_bounds();
                out = Some(match out {
                    Some(o) => o.union(&b),
                    None => b,
                });
            }
        }
        if out.is_some() {
            return out;
        }
        drop(frame);
        self.block_bounds(top)
    }

    /// Where the gutter buttons (`+` / handle) of `top` hang: beside the
    /// hovered child block, and never up at the window's top edge when a
    /// tall block's top has scrolled out of the viewport.
    pub(crate) fn gutter_bounds(&self, top: BlockId) -> Option<Bounds<Pixels>> {
        let anchor = self.hover_anchor.unwrap_or(top);
        let b = self.anchor_bounds(top, anchor)?;
        let view_top = self
            .scroll_handle
            .as_ref()
            .map(|h| h.bounds().top())
            .unwrap_or(px(0.));
        let top_y = b.top().max(view_top);
        if top_y == b.top() {
            Some(b)
        } else {
            Some(Bounds::new(
                point(b.left(), top_y),
                gpui::size(b.size.width, b.bottom() - top_y),
            ))
        }
    }

    /// Vertical centre of the first laid-out line of `anchor` (a child of
    /// top-level `top`), so the gutter buttons align with that text line.
    fn first_line_center(&self, top: BlockId, anchor: BlockId) -> Option<Pixels> {
        let frame = self.frame.borrow();
        let mut first: Option<(Pixels, Pixels)> = None;
        for leaf in &frame.leaves {
            let path = self.model.doc.path(leaf.info.block);
            if path.get(1) != Some(&top) {
                continue;
            }
            if leaf.info.block == anchor || path.get(2) == Some(&anchor) {
                let b = leaf.layout_bounds();
                if first.is_none_or(|(top, _)| b.top() < top) {
                    first = Some((b.top(), b.top() + leaf.line_height() / 2.));
                }
            }
        }
        first.map(|(_, center)| center)
    }

    /// Top of the gutter buttons for hovering `top`: they line up with the
    /// vertical centre of the first text line of the block they belong to
    /// (never above the gutter's own clamped top).
    pub(crate) fn gutter_button_top(&self, top: BlockId) -> Option<Pixels> {
        let b = self.gutter_bounds(top)?;
        let anchor = self.hover_anchor.unwrap_or(top);
        Some(
            self.first_line_center(top, anchor)
                .map(|center| (center - px(GUTTER_BTN / 2.)).max(b.top()))
                .unwrap_or(b.top() + px(1.)),
        )
    }

    fn block_bounds_borrowed(
        &self,
        frame: &super::frame::FrameLayout,
        block: BlockId,
    ) -> Option<Bounds<Pixels>> {
        let mut out: Option<Bounds<Pixels>> = None;
        for leaf in &frame.leaves {
            let path = self.model.doc.path(leaf.info.block);
            if path.get(1) == Some(&block) {
                let b = leaf.layout_bounds();
                out = Some(match out {
                    Some(o) => o.union(&b),
                    None => b,
                });
            }
        }
        out
    }

    /// The painted box of a leaf's block: code blocks include their padding,
    /// border and line-number gutter; other leaves are just their text bounds.
    pub(crate) fn block_box_bounds(
        leaf: &LeafGeom,
        kind: Option<&BlockKindData>,
        content_right: Option<Pixels>,
    ) -> Bounds<Pixels> {
        let b = leaf.layout_bounds();
        if !matches!(kind, Some(BlockKindData::CodeBlock { .. })) {
            return b;
        }
        let left = b.left() - px(CODE_PAD_LEFT + CODE_BORDER);
        let top = b.top() - px(CODE_PAD_TOP + CODE_BORDER);
        let bottom = b.bottom() + px(CODE_PAD_BOTTOM + CODE_BORDER);
        let right = content_right
            .filter(|r| *r > b.left())
            .unwrap_or_else(|| b.right())
            .max(b.left());
        Bounds::from_corners(point(left, top), point(right, bottom))
    }

    /// The code block whose box contains `at` (smallest when nested).
    fn code_block_at(&self, at: Point<Pixels>) -> Option<BlockId> {
        let frame = self.frame.borrow();
        let content_right = frame.content.map(|c| c.right());
        let mut best: Option<(BlockId, Pixels)> = None;
        for leaf in &frame.leaves {
            let block = leaf.info.block;
            let kind = self.model.doc.kind(block);
            let Some(BlockKindData::CodeBlock { .. }) = kind else {
                continue;
            };
            let box_bounds = Self::block_box_bounds(leaf, kind, content_right);
            if box_bounds.contains(&at) {
                let height = box_bounds.size.height;
                if best.is_none_or(|(_, h)| height < h) {
                    best = Some((block, height));
                }
            }
        }
        best.map(|(block, _)| block)
    }

    /// Track the block whose gutter (`+` / handle) should show; repaint on
    /// change. Called from `hover_at` on pointer moves without a button.
    pub(crate) fn update_hover_block(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let readonly = self.is_readonly();
        let (hit, anchor) = match if readonly { None } else { self.top_block_at(at) } {
            Some((top, anchor)) => (Some(top), Some(anchor)),
            None => (None, None),
        };
        let code_hit = if readonly {
            None
        } else {
            self.code_block_at(at)
        };
        if hit != self.hover_block || anchor != self.hover_anchor || code_hit != self.hover_code {
            self.hover_block = hit;
            self.hover_anchor = anchor;
            self.hover_code = code_hit;
            cx.notify();
        }
    }

    /// The `+` menu's `正文`: insert an empty paragraph right after `block`
    /// and move the caret there.
    #[cfg(test)]
    pub(crate) fn insert_paragraph_after(&mut self, block: BlockId, cx: &mut Context<Self>) {
        self.insert_block_after(block, SlashItem::Text, cx);
    }

    /// Insert a new block of `item`'s type after `target` (the hovered list
    /// item / quote paragraph or top-level block). `正文` goes right after
    /// the hovered block; every other type cannot live inside a list or
    /// quote, so it is inserted after the whole top-level block and then
    /// converted from its fresh empty paragraph.
    pub(crate) fn insert_block_after(
        &mut self,
        target: BlockId,
        item: SlashItem,
        cx: &mut Context<Self>,
    ) {
        if self.is_readonly() {
            return;
        }
        self.end_composition();
        self.model.break_coalescing();
        let top = self.model.doc.path(target).get(1).copied().unwrap_or(target);
        let host = if matches!(item, SlashItem::Text) {
            target
        } else {
            top
        };
        let result = self.model.transact(EditOrigin::Command("insert_block"), |tx| {
            let (parent, index) = tx
                .doc
                .index_in_parent(host)
                .ok_or(CommandError::Unsupported("insert_block"))?;
            let para = DetachedBlock::paragraph(InlineText::new());
            let caret_block = para.id;
            let new_block = match tx.doc.kind(host) {
                Some(BlockKindData::ListItem { checked, .. })
                    if matches!(item, SlashItem::Text) =>
                {
                    let checked = checked.map(|_| false);
                    DetachedBlock::container(
                        BlockKindData::ListItem {
                            checked,
                            spread: false,
                        },
                        vec![para],
                    )
                }
                _ => para,
            };
            tx.insert(parent, index + 1, vec![new_block])
                .map_err(CommandError::from)?;
            Ok(Some(BlockSelection::caret(BlockPosition::new(caret_block, 0))))
        });
        if result.is_err() {
            return;
        }
        if matches!(item, SlashItem::Text) {
            self.model.break_coalescing();
            self.after_edit(EditOrigin::Command("insert_block"), cx);
            return;
        }
        self.convert_new_block(item, cx);
    }

    /// Arm a block reorder drag from the gutter handle under `at`: `block`
    /// (the hovered list item, or the hovered top-level block) moves among
    /// its own siblings.
    pub(crate) fn arm_block_drag_for(
        &mut self,
        block: BlockId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.is_readonly() {
            return;
        }
        self.end_composition();
        self.dragging = false;
        let _ = self.model.set_selection(BlockSelection::Blocks {
            anchor: block,
            head: block,
        });
        self.block_drag = Some(super::state::BlockDrag {
            block,
            start: at,
            active: false,
            drop: None,
        });
        self.selection_changed(cx);
    }

    /// Copy the hovered code block's text and show "已复制" for a moment.
    pub(crate) fn copy_code_block(&mut self, block: BlockId, cx: &mut Context<Self>) {
        let Some(text) = self.model.doc.plain(block).map(str::to_string) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied_code = Some(block);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1400))
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.copied_code == Some(block) {
                    state.copied_code = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Open (or, when already open for `block`, close) the code-language
    /// dropdown, anchored at window point `at`.
    pub(crate) fn toggle_code_lang_menu(
        &mut self,
        block: BlockId,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.is_readonly() {
            return;
        }
        if self
            .code_lang_menu
            .as_ref()
            .is_some_and(|menu| menu.block == block)
        {
            self.code_lang_menu = None;
        } else {
            self.code_lang_menu = Some(CodeLangMenu { block, at });
        }
        cx.notify();
    }

    pub(crate) fn close_code_lang_menu(&mut self, cx: &mut Context<Self>) {
        if self.code_lang_menu.take().is_some() {
            cx.notify();
        }
    }

    /// Change the fence language of `block` (one undo step); `None` or an
    /// empty string means plain text. Closes the language dropdown.
    pub(crate) fn set_code_block_lang(
        &mut self,
        block: BlockId,
        lang: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_readonly() {
            return false;
        }
        let Some(BlockKindData::CodeBlock {
            lang: old_lang,
            meta,
        }) = self.model.doc.kind(block).cloned()
        else {
            return false;
        };
        let lang = lang
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(SharedString::from);
        self.code_lang_menu = None;
        if old_lang == lang {
            cx.notify();
            return false;
        }
        self.end_composition();
        self.model.break_coalescing();
        let result = self.model.transact(EditOrigin::Command("code_lang"), |tx| {
            tx.set_kind(
                block,
                BlockKindData::CodeBlock {
                    lang: lang.clone(),
                    meta: meta.clone(),
                },
            )?;
            Ok(None)
        });
        self.model.break_coalescing();
        if result.is_ok() {
            self.after_edit(EditOrigin::Command("code_lang"), cx);
            true
        } else {
            cx.notify();
            false
        }
    }
}

// ------------------------------------------------------------------ images

impl BlockEditorState {
    /// The image atom when `block` is a top-level paragraph whose whole
    /// content is one image (`![alt](url)`).
    pub(crate) fn sole_image(&self, block: BlockId) -> Option<ImageNode> {
        let path = self.model.doc.path(block);
        if path.len() != 2 {
            return None;
        }
        if !matches!(self.model.doc.kind(block), Some(BlockKindData::Paragraph)) {
            return None;
        }
        let inline = self.model.doc.inline(block)?;
        let mut pieces = inline.pieces();
        let (range, _, atom) = pieces.next()?;
        if pieces.next().is_some() || range.len() != ATOM_LEN {
            return None;
        }
        match atom {
            Some(InlineAtom::Image(image)) => Some(image.clone()),
            _ => None,
        }
    }

    /// Change the alt text (`None` keeps it) or URL of the image atom in
    /// `block`. One undo step; returns whether anything changed.
    pub(crate) fn set_image_attr(
        &mut self,
        block: BlockId,
        alt: Option<String>,
        url: Option<SharedUri>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_readonly() {
            return false;
        }
        let Some(inline) = self.model.doc.inline(block).cloned() else {
            return false;
        };
        let Some((offset, old)) = inline.pieces().find_map(|(range, _, atom)| match atom {
            Some(InlineAtom::Image(image)) => Some((range.start, image.clone())),
            _ => None,
        }) else {
            return false;
        };
        let mut image = old.clone();
        if let Some(alt) = alt {
            image.alt = if alt.trim().is_empty() {
                None
            } else {
                Some(alt.into())
            };
        }
        if let Some(url) = url {
            image.url = url;
        }
        if image == old {
            return false;
        }
        let marks = inline
            .pieces()
            .find(|(r, _, _)| r.start == offset)
            .map(|(_, m, _)| m.clone())
            .unwrap_or_default();
        let replacement = InlineText::atom(InlineAtom::Image(image), marks);
        self.end_composition();
        self.model.break_coalescing();
        let result = self.model.transact(EditOrigin::Command("image_attr"), |tx| {
            tx.replace_text(block, offset..offset + ATOM_LEN, replacement.clone())
                .map_err(CommandError::from)?;
            Ok(None)
        });
        self.model.break_coalescing();
        if result.is_ok() {
            self.after_edit(EditOrigin::Command("image_attr"), cx);
            true
        } else {
            false
        }
    }

    /// The alt text of the single image atom in `block`, if any.
    pub fn image_alt(&self, block: BlockId) -> Option<String> {
        self.sole_image(block)
            .map(|i| i.alt.as_deref().unwrap_or_default().to_string())
    }

    // ------------------------------------------------- host-facing helpers

    /// Set the URL of the single image atom in `block` (host uploads/replaces
    /// a resource). One undo step; returns whether anything changed.
    pub fn set_image_url(&mut self, block: BlockId, url: &str, cx: &mut Context<Self>) -> bool {
        self.set_image_attr(block, None, Some(url.into()), cx)
    }

    /// Set the alt text of the single image atom in `block` (the caption row
    /// asks the host for new text). One undo step.
    pub fn set_image_alt(&mut self, block: BlockId, alt: &str, cx: &mut Context<Self>) -> bool {
        self.set_image_attr(block, Some(alt.to_string()), None, cx)
    }

    /// Insert Markdown at the caret (host-side resource insertion, e.g. a
    /// picked or pasted image). Multi-block Markdown becomes blocks, a lone
    /// `![alt](url)` becomes an image atom. Returns whether the document
    /// changed.
    pub fn insert_markdown(&mut self, markdown: &str, cx: &mut Context<Self>) -> bool {
        if self.is_readonly() {
            return false;
        }
        let before = self.model.revision();
        self.edit(
            EditOrigin::Paste,
            |model| {
                if model.paste_blocks(markdown)? {
                    return Ok(());
                }
                if model.paste_inline_markdown(markdown)? {
                    return Ok(());
                }
                model.insert_text(markdown, EditOrigin::Paste)
            },
            cx,
        );
        self.model.revision() != before
    }
}

/// The caption row shown under an image block: the alt text (or a
/// placeholder) is clickable to edit; the button on the right uploads or
/// replaces the image. `None` when `block` is not an image block.
pub(crate) fn image_caption_row(
    state: &Entity<BlockEditorState>,
    block: BlockId,
    cx: &App,
) -> Option<AnyElement> {
    let image = state.read(cx).sole_image(block)?;
    let theme = cx.theme();
    let fg = theme.foreground;
    let muted = theme.muted_foreground;
    let hover_bg = theme.muted;
    let alt = image.alt.as_deref().unwrap_or_default().to_string();
    let has_caption = !alt.trim().is_empty();
    let url_empty = image.url.to_string().is_empty();

    let caption = {
        let entity = state.clone();
        let alt = alt.clone();
        div()
            .id(("img-caption", block.as_u64() as usize))
            .flex_1()
            .min_w_0()
            .text_sm()
            .cursor_pointer()
            .text_color(if has_caption { fg } else { muted })
            .child(if has_caption {
                alt.clone()
            } else {
                "图片说明".to_string()
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                entity.update(cx, |_, cx| {
                    cx.emit(BlockEditorEvent::ImageCaptionRequested {
                        block,
                        alt: alt.clone(),
                    });
                });
            })
    };
    let replace = {
        let entity = state.clone();
        div()
            .id(("img-replace", block.as_u64() as usize))
            .px_2()
            .py_0p5()
            .rounded(px(4.))
            .text_xs()
            .cursor_pointer()
            .text_color(muted)
            .hover(move |s| s.bg(hover_bg).text_color(fg))
            .child(if url_empty { "上传图片" } else { "更换图片" })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                entity.update(cx, |_, cx| {
                    cx.emit(BlockEditorEvent::ImageReplaceRequested { block });
                });
            })
    };
    Some(
        div()
            .id(("img-caption-row", block.as_u64() as usize))
            .w_full()
            .pb_1()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(caption)
            .child(replace)
            .into_any_element(),
    )
}

// ------------------------------------------------------------ overlay paint

/// Paint layers (higher draws on top): 1 for block handles and code-block
/// corner controls, 4 for popup menus (above the host app's status bar, which
/// draws at layer 3 between them).
fn anchored_overlay(pos: Point<Pixels>, child: impl IntoElement) -> AnyElement {
    deferred(
        anchored()
            .position(pos)
            .position_mode(gpui::AnchoredPositionMode::Window)
            .child(child),
    )
    .with_priority(1)
    .into_any_element()
}

/// Paints line numbers in the left padding of every code block. Runs from the
/// editor's paint pass (inside the scroll content, so the numbers scroll and
/// clip with the code) and only touches rows inside `visible_bounds`.
pub(crate) fn paint_code_line_numbers(
    state: &Entity<BlockEditorState>,
    visible_bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if visible_bounds.is_empty() {
        return;
    }
    let (font_family, blocks) = {
        let s = state.read(cx);
        let frame = s.frame.borrow();
        let mut blocks = Vec::new();
        for leaf in &frame.leaves {
            let block = leaf.info.block;
            let Some(BlockKindData::CodeBlock { .. }) = s.model.doc.kind(block) else {
                continue;
            };
            let Some(code) = s.model.doc.plain(block) else {
                continue;
            };
            let count = code.bytes().filter(|b| *b == b'\n').count() + 1;
            let b = leaf.layout_bounds();
            blocks.push((
                count,
                leaf.caret_point(0).y,
                b.left(),
                leaf.line_height(),
                b.bottom(),
            ));
        }
        (cx.theme().mono_font_family.clone(), blocks)
    };
    let font = gpui::font(font_family);
    let color: Hsla = rgb(0xb3bac5).into();
    let code_bg: Hsla = rgb(0xf8f8f8).into();
    let text_size = px(13.5);
    for (count, y0, code_left, line_h, text_bottom) in blocks {
        if line_h <= px(0.) {
            continue;
        }
        let box_left = code_left - px(CODE_PAD_LEFT + CODE_BORDER);
        let box_top = (y0 - px(CODE_PAD_TOP + CODE_BORDER)).max(visible_bounds.top());
        let box_bottom =
            (text_bottom + px(CODE_PAD_BOTTOM + CODE_BORDER)).min(visible_bounds.bottom());
        let gutter_right = code_left - px(6.);
        let inner_left = box_left + px(CODE_BORDER);
        let inner_top = box_top + px(CODE_BORDER);
        let inner_bottom = box_bottom - px(CODE_BORDER);
        if inner_bottom > inner_top && gutter_right > inner_left {
            // The gutter's own background masks code scrolling sideways under
            // it. It stays inside the 1px border so the block's outline (most
            // visibly its rounded left edge) remains intact.
            window.paint_quad(
                fill(
                    Bounds::from_corners(
                        point(inner_left, inner_top),
                        point(gutter_right, inner_bottom),
                    ),
                    code_bg,
                )
                .corner_radii(px(2.)),
            );
        }
        let total = line_h * count as f32;
        if y0 + total <= visible_bounds.top() || y0 >= visible_bounds.bottom() {
            continue;
        }
        let digits = count.to_string().len() as f32;
        let col_w = px(digits * 8. + 8.);
        let col_x = code_left - px(8.) - col_w;
        let first = (((visible_bounds.top() - y0) / line_h).floor().max(0.)) as usize;
        let end = ((((visible_bounds.bottom() - y0) / line_h).ceil().max(0.)) as usize).min(count);
        for i in first.min(count)..end {
            let text: SharedString = (i + 1).to_string().into();
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                ..Default::default()
            };
            let line = window
                .text_system()
                .shape_line(text, text_size, &[run], None);
            let origin = point(col_x, y0 + line_h * i as f32);
            let _ = line.paint(origin, line_h, TextAlign::Right, Some(col_w), window, cx);
        }
    }
}

/// Deferred overlays: gutter `+` / handle, code copy button and the slash
/// menu. Rendered from `BlockEditor::render` next to the table menu.
pub(crate) fn render_chrome(state: &Entity<BlockEditorState>, cx: &App) -> Vec<AnyElement> {
    let mut out: Vec<AnyElement> = Vec::new();
    let theme = cx.theme();
    let fg = theme.foreground;
    let muted = theme.muted_foreground;
    let hover_bg = theme.list_hover;
    let border = theme.border;
    let bg = theme.popover;
    let focus = state.read(cx).focus_handle.clone();
    let s = state.read(cx);
    if !s.is_readonly()
        && let Some(block) = s.hover_block
        && let Some(b) = s.gutter_bounds(block)
        && let Some(btn_top) = s.gutter_button_top(block)
        && b.left() >= px(PLUS_OFFSET + 4.)
    {
        // The buttons act on what the gutter hangs beside: the hovered list
        // item (or quote paragraph) when the top-level block is a container,
        // otherwise the top-level block itself. Tables keep their own handle
        // and only ever add after themselves.
        let is_table = matches!(s.model.doc.kind(block), Some(BlockKindData::Table { .. }));
        let target = if is_table {
            block
        } else {
            s.hover_anchor.unwrap_or(block)
        };
        // `+`: open the block-type menu, anchored at the block's top-left.
        {
            let entity = state.clone();
            let focus = focus.clone();
            let menu_at = point(b.left(), b.top());
            let open = s
                .plus_menu
                .as_ref()
                .is_some_and(|menu| menu.target == target);
            let plus_color = if open { fg } else { muted };
            let plus_group = format!("gutter-plus-{}", target.as_u64());
            let plus_bar = |w: f32, h: f32| {
                div()
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(PLUS_STROKE / 2.))
                    .bg(plus_color)
                    .group_hover(plus_group.clone(), move |s| s.bg(fg))
            };
            let plus_icon = div()
                .relative()
                .w(px(HANDLE_DOTS_H))
                .h(px(HANDLE_DOTS_H))
                .child(
                    plus_bar(HANDLE_DOTS_H, PLUS_STROKE)
                        .absolute()
                        .left(px(0.))
                        .top(px((HANDLE_DOTS_H - PLUS_STROKE) / 2.)),
                )
                .child(
                    plus_bar(PLUS_STROKE, HANDLE_DOTS_H)
                        .absolute()
                        .top(px(0.))
                        .left(px((HANDLE_DOTS_H - PLUS_STROKE) / 2.)),
                );
            let btn = div()
                .id(("block-add", target.as_u64() as usize))
                .group(plus_group)
                .w(px(GUTTER_BTN))
                .h(px(GUTTER_BTN))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .when(open, |this| this.bg(hover_bg))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .child(plus_icon)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus, cx);
                    entity.update(cx, |state, cx| {
                        state.toggle_plus_menu(target, menu_at, cx);
                    });
                });
            out.push(anchored_overlay(
                point(b.left() - px(PLUS_OFFSET), btn_top),
                btn,
            ));
        }
        // Drag handle (tables use their own corner handle).
        if !is_table {
            let entity = state.clone();
            let focus = focus.clone();
            let handle = div()
                .id(("block-handle", target.as_u64() as usize))
                .w(px(GUTTER_BTN))
                .h(px(GUTTER_BTN))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus, cx);
                    let at = event.position;
                    entity.update(cx, |state, cx| {
                        state.arm_block_drag_for(target, at, cx);
                    });
                })
                .child(
                    div().flex().flex_col().gap(px(HANDLE_DOT_GAP)).children(
                        (0..3).map(|_| {
                            div()
                                .flex()
                                .gap(px(HANDLE_DOT_GAP))
                                .children((0..2).map(|_| {
                                    div()
                                        .w(px(HANDLE_DOT))
                                        .h(px(HANDLE_DOT))
                                        .rounded(px(HANDLE_DOT / 2.))
                                        .bg(muted)
                                }))
                                .into_any_element()
                        }),
                    ),
                );
            out.push(anchored_overlay(
                point(b.left() - px(HANDLE_OFFSET), btn_top),
                handle,
            ));
        }
    }

    // Code block corner controls (language dropdown + copy button), pinned to
    // the block's top-right corner. They also stay visible while the language
    // list is open even if the pointer leaves the block.
    let code_control_block = s
        .hover_code
        .or_else(|| s.code_lang_menu.as_ref().map(|menu| menu.block));
    if let Some(block) = code_control_block
        && matches!(s.model.doc.kind(block), Some(BlockKindData::CodeBlock { .. }))
    {
        let lang = match s.model.doc.kind(block) {
            Some(BlockKindData::CodeBlock { lang, .. }) => {
                lang.clone().filter(|l| !l.as_ref().is_empty())
            }
            _ => None,
        };
        let box_rect = {
            let frame = s.frame.borrow();
            frame.leaf(block).map(|leaf| {
                let top = leaf.bounds().top() - px(CODE_PAD_TOP + CODE_BORDER);
                let right = frame
                    .content
                    .map(|c| c.right())
                    .unwrap_or_else(|| leaf.bounds().left() + px(792.));
                (top, right)
            })
        };
        if let Some((box_top, box_right)) = box_rect {
            let ctrl_top = (box_top + px(CODE_CTRL_TOP)).max(px(0.));
            let copy_x = box_right - px(CODE_CTRL_RIGHT + CODE_COPY_W);
            let label = code_language_label(lang.as_deref());
            let lang_w = code_lang_button_width(&label);
            let lang_x = copy_x - px(CODE_CTRL_GAP + lang_w);
            let lang_open = s
                .code_lang_menu
                .as_ref()
                .is_some_and(|menu| menu.block == block);

            // Language dropdown button.
            let entity = state.clone();
            let focus_lang = focus.clone();
            let lang_btn = div()
                .id(("code-lang", block.as_u64() as usize))
                .h(px(CODE_CTRL_H))
                .w(px(lang_w))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .rounded(px(4.))
                .bg(rgb(if lang_open { 0xe1e6ec } else { 0xeceff3 }))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(0x4b5563))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(0xe2e7ed)).text_color(rgb(0x1f2733)))
                .child(label)
                .child(div().text_size(px(10.)).text_color(rgb(0x6b7280)).child("▾"))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus_lang, cx);
                    let at = point(lang_x, ctrl_top + px(CODE_CTRL_H + 4.));
                    entity.update(cx, |state, cx| state.toggle_code_lang_menu(block, at, cx));
                });
            out.push(anchored_overlay(point(lang_x, ctrl_top), lang_btn));

            // Copy button.
            let copied = s.copied_code == Some(block);
            let entity = state.clone();
            let focus2 = focus.clone();
            let btn = div()
                .id(("code-copy", block.as_u64() as usize))
                .h(px(CODE_CTRL_H))
                .w(px(CODE_COPY_W))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .bg(rgb(if copied { 0xe3f4e6 } else { 0xeceff3 }))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(if copied { 0x1f6b3a } else { 0x4b5563 }))
                .cursor_pointer()
                .hover(move |s| {
                    s.bg(rgb(if copied { 0xe3f4e6 } else { 0xe2e7ed }))
                        .text_color(rgb(if copied { 0x1f6b3a } else { 0x1f2733 }))
                })
                .child(if copied { "已复制" } else { "复制" })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus2, cx);
                    entity.update(cx, |state, cx| state.copy_code_block(block, cx));
                });
            out.push(anchored_overlay(point(copy_x, ctrl_top), btn));
        }
    }

    // Code-language dropdown list.
    if let Some(menu) = s.code_lang_menu.clone()
        && matches!(
            s.model.doc.kind(menu.block),
            Some(BlockKindData::CodeBlock { .. })
        )
    {
        let current = match s.model.doc.kind(menu.block) {
            Some(BlockKindData::CodeBlock { lang, .. }) => {
                lang.as_deref().unwrap_or("").trim().to_string()
            }
            _ => String::new(),
        };
        let plain = current.is_empty()
            || current.eq_ignore_ascii_case("text")
            || current.eq_ignore_ascii_case("plain")
            || current.eq_ignore_ascii_case("plaintext");
        let mut list = Vec::with_capacity(CODE_LANGUAGES.len());
        for (ix, language) in CODE_LANGUAGES.iter().enumerate() {
            let selected = if language.token.is_empty() {
                plain
            } else {
                language.token.eq_ignore_ascii_case(&current)
            };
            let entity = state.clone();
            let focus_item = focus.clone();
            let name = language.label;
            let token = language.token;
            let block = menu.block;
            list.push(
                div()
                    .id(("code-lang-item", ix))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_color(fg)
                    .when(selected, |this| {
                        this.bg(hover_bg).font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .child(name)
                    .when(selected, |this| this.child(div().text_color(muted).child("✓")))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus_item, cx);
                        entity.update(cx, |state, cx| {
                            state.set_code_block_lang(
                                block,
                                (!token.is_empty()).then_some(token),
                                cx,
                            );
                        });
                    })
                    .into_any_element(),
            );
        }
        let entity = state.clone();
        let panel = div()
            .id("block-editor-code-lang-menu")
            .occlude()
            .w(px(180.))
            .max_h(px(280.))
            .overflow_y_scroll()
            .p_1()
            .bg(bg)
            .text_color(fg)
            .text_size(px(13.))
            .border_1()
            .border_color(border)
            .rounded(px(6.))
            .shadow_md()
            .child(div().flex().flex_col().children(list))
            .on_mouse_down_out(move |_, _, cx| {
                entity.update(cx, |state, cx| state.close_code_lang_menu(cx));
            });
        out.push(
            deferred(
                anchored()
                    .position(menu.at)
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(4)
            .into_any_element(),
        );
    }

    // Slash menu.
    if let Some(menu) = s.slash_menu.clone() {
        let items = slash_items(&menu.query);
        let mut list = Vec::new();
        if items.is_empty() {
            list.push(
                div()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .text_color(muted)
                    .child("没有匹配的块")
                    .into_any_element(),
            );
        }
        for (ix, item) in items.iter().enumerate() {
            let selected = ix == menu.selected;
            let entity = state.clone();
            let focus3 = focus.clone();
            let item = *item;
            let block = menu.block;
            list.push(
                div()
                    .id(("slash-item", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(selected, |this| this.bg(hover_bg))
                    .text_color(fg)
                    .text_sm()
                    .hover(move |s| s.bg(hover_bg))
                    .child(
                        div()
                            .w(px(22.))
                            .flex()
                            .justify_center()
                            .text_color(muted)
                            .child(item.hint()),
                    )
                    .child(item.label())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus3, cx);
                        entity.update(cx, |state, cx| state.accept_slash(block, item, cx));
                    })
                    .into_any_element(),
            );
        }
        let panel = div()
            .id("block-editor-slash-menu")
            .occlude()
            .w(px(220.))
            .max_h(px(300.))
            .overflow_y_scroll()
            .p_1()
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(px(6.))
            .shadow_md()
            .child(div().flex().flex_col().children(list));
        let entity = state.clone();
        let panel = panel.on_mouse_down_out(move |_, _, cx| {
            entity.update(cx, |state, cx| {
                if state.slash_menu.is_some() {
                    state.slash_menu = None;
                    cx.notify();
                }
            });
        });
        out.push(
            deferred(
                anchored()
                    .position(menu.at)
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(4)
            .into_any_element(),
        );
    }

    // Gutter `+` block menu (Crepe's text / list / insert groups).
    if let Some(menu) = s.plus_menu.as_ref() {
        let at = menu.at;
        let active_tab = menu.tab;
        let selected = menu.selected;
        let scroll = menu.scroll.clone();
        let mut tabs: Vec<AnyElement> = Vec::with_capacity(PLUS_GROUPS.len());
        for (ix, (label, _)) in PLUS_GROUPS.iter().enumerate() {
            let active = ix == active_tab;
            let entity = state.clone();
            tabs.push(
                div()
                    .id(("plus-tab", ix))
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .when(active, |this| this.bg(rgb(0xe4e9f2)))
                    .when(!active, |this| this.hover(move |s| s.bg(hover_bg)))
                    .child(*label)
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        entity.update(cx, |state, cx| state.set_plus_tab(ix, cx));
                    })
                    .into_any_element(),
            );
        }
        let tab_bar = div()
            .h(px(PLUS_TAB_BAR_H))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .children(tabs);

        let mut rows: Vec<AnyElement> = Vec::new();
        let mut index = 0usize;
        for (group, (label, items)) in PLUS_GROUPS.iter().enumerate() {
            if group > 0 {
                rows.push(
                    div()
                        .h(px(PLUS_GROUP_H))
                        .mx(px(4.))
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(border)
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .h(px(PLUS_GROUP_H - 6.))
                                .flex()
                                .items_center()
                                .px(px(4.))
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(muted)
                                .child(*label),
                        )
                        .into_any_element(),
                );
            }
            for item in items.iter().copied() {
                let entity = state.clone();
                let focus_row = focus.clone();
                let is_selected = index == selected;
                let row_index = index;
                rows.push(
                    div()
                        .id(("plus-item", row_index))
                        .h(px(PLUS_ITEM_H))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_size(px(14.))
                        .text_color(fg)
                        .when(is_selected, |this| this.bg(hover_bg))
                        .hover(move |s| s.bg(hover_bg))
                        .child(
                            div()
                                .w(px(20.))
                                .flex()
                                .justify_center()
                                .child(block_icon(item, muted)),
                        )
                        .child(item.label())
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            window.focus(&focus_row, cx);
                            entity.update(cx, |state, cx| state.accept_plus(item, cx));
                        })
                        .into_any_element(),
                );
                index += 1;
            }
        }
        let list = div()
            .id("block-editor-plus-list")
            .h(px(PLUS_LIST_H))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .px(px(PLUS_LIST_PAD))
            .py(px(PLUS_LIST_PAD))
            .child(div().flex().flex_col().children(rows));
        let entity = state.clone();
        let panel = div()
            .id("block-editor-plus-menu")
            .occlude()
            .w(px(PLUS_MENU_W))
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .border_1()
            .border_color(border)
            .rounded(px(8.))
            .shadow_md()
            .child(tab_bar)
            .child(list)
            .on_mouse_down_out(move |_, _, cx| {
                entity.update(cx, |state, cx| state.close_plus_menu(cx));
            });
        out.push(
            deferred(
                anchored()
                    .position(at)
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .with_priority(4)
            .into_any_element(),
        );
    }
    out
}
