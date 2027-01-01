//! Rendering for [`AppView`]: shell, sidebar, note list, editor chrome, modals.

use crate::app::*;
use crate::outline::*;
use crate::theme::*;
use crate::{
    About, FocusSearch, NewNote, QuitApp, SaveAndSync, SyncNow, SyncPreview, SyncSettings,
    ToggleMode, ViewSource, ViewWysiwyg,
};
use chrono::{Datelike, Local, TimeZone, Timelike};
use gpui_kit::base::{ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, Input, InputState};
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use joplin_core::model::{Folder, NoteSummary};
use std::rc::Rc;

// Paint layers for `deferred` overlays (higher draws on top). The editor uses
// 1 for block handles and code-block buttons and 4 for its popup menus; the
// outline drawer uses 2; the app chrome (status bar, dialogs, toasts) fills
// the layers around them.
const LAYER_STATUS_BAR: usize = 3;
const LAYER_MODAL: usize = 5;
const LAYER_TOAST: usize = 6;

// ------------------------------------------------------------------ helpers

/// Time stamp for the status bar: "刚刚 / 12 分钟前 / 3 小时前 / 11月9日 14:20".
pub fn format_sync_stamp(ts: i64) -> String {
    if ts == 0 {
        return "尚未同步".into();
    }
    let now = Local::now().timestamp_millis();
    let minutes = ((now - ts) / 60_000).max(0);
    if minutes < 1 {
        return "刚刚".into();
    }
    if minutes < 60 {
        return format!("{minutes} 分钟前");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours} 小时前");
    }
    match Local.timestamp_millis_opt(ts).single() {
        Some(d) => format!("{}月{}日 {:02}:{:02}", d.month(), d.day(), d.hour(), d.minute()),
        None => "尚未同步".into(),
    }
}

/// Short stamp for the editor header: "今天 21:05 / 11月9日 21:05 / 2025年11月9日".
pub fn format_updated(ts: i64) -> String {
    if ts == 0 {
        return "—".into();
    }
    let Some(d) = Local.timestamp_millis_opt(ts).single() else {
        return "—".into();
    };
    let now = Local::now();
    if d.date_naive() == now.date_naive() {
        return format!("今天 {:02}:{:02}", d.hour(), d.minute());
    }
    if d.year() == now.year() {
        return format!("{}月{}日 {:02}:{:02}", d.month(), d.day(), d.hour(), d.minute());
    }
    format!("{}年{}月{}日", d.year(), d.month(), d.day())
}

/// Compact time for note cards.
pub fn format_card_time(ts: i64) -> String {
    if ts == 0 {
        return String::new();
    }
    let Some(d) = Local.timestamp_millis_opt(ts).single() else {
        return String::new();
    };
    let now = Local::now();
    if d.date_naive() == now.date_naive() {
        return format!("{:02}:{:02}", d.hour(), d.minute());
    }
    if d.year() == now.year() {
        return format!("{}月{}日", d.month(), d.day());
    }
    format!("{}/{}/{}", d.year(), d.month(), d.day())
}

pub fn format_full_time(ts: i64) -> String {
    if ts == 0 {
        return "尚未同步".into();
    }
    Local
        .timestamp_millis_opt(ts)
        .single()
        .map(|d| {
            format!(
                "{}/{}/{} {:02}:{:02}:{:02}",
                d.year(),
                d.month(),
                d.day(),
                d.hour(),
                d.minute(),
                d.second()
            )
        })
        .unwrap_or_else(|| "尚未同步".into())
}

/// Sort key approximating JavaScript's `localeCompare(..., "zh-CN")`:
/// Han titles first (by pinyin, each syllable with its tone number so the
/// result matches ICU on Chinese Windows), then Latin/symbol titles by their
/// lowercased spelling.
fn zh_sort_key(title: &str) -> (u8, String) {
    use pinyin::ToPinyin;
    let mut key = String::with_capacity(title.len() * 3);
    let mut starts_with_han = false;
    for (index, ch) in title.chars().enumerate() {
        if let Some(pinyin) = ch.to_pinyin() {
            if index == 0 {
                starts_with_han = true;
            }
            key.push_str(pinyin.with_tone_num_end());
        } else {
            for lower in ch.to_lowercase() {
                key.push(lower);
            }
        }
    }
    (if starts_with_han { 0 } else { 1 }, key)
}

fn visible_folders(folders: &[Folder], expanded: &std::collections::HashSet<String>) -> Vec<(Folder, usize, bool)> {
    use std::collections::HashMap;
    let mut children: HashMap<Option<String>, Vec<Folder>> = HashMap::new();
    let ids: std::collections::HashSet<&str> = folders.iter().map(|f| f.id.as_str()).collect();
    for f in folders {
        let parent = if f.parent_id.is_empty() || !ids.contains(f.parent_id.as_str()) {
            None
        } else {
            Some(f.parent_id.clone())
        };
        children.entry(parent).or_default().push(f.clone());
    }
    for list in children.values_mut() {
        list.sort_by(|a, b| zh_sort_key(&a.title).cmp(&zh_sort_key(&b.title)));
    }
    let mut out = Vec::new();
    fn walk(
        children: &HashMap<Option<String>, Vec<Folder>>,
        parent: Option<String>,
        depth: usize,
        expanded: &std::collections::HashSet<String>,
        out: &mut Vec<(Folder, usize, bool)>,
    ) {
        let Some(list) = children.get(&parent) else {
            return;
        };
        for f in list {
            let has = children.get(&Some(f.id.clone())).is_some_and(|c| !c.is_empty());
            out.push((f.clone(), depth, has));
            if has && expanded.contains(&f.id) {
                walk(children, Some(f.id.clone()), depth + 1, expanded, out);
            }
        }
    }
    walk(&children, None, 0, expanded, &mut out);
    out
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1p5()
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        .flex_none()
        .when(primary, |d| {
            d.bg(rgb(ACCENT))
                .text_color(rgb(0xffffff))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(|s| s.bg(rgb(0x1a3fbd)))
        })
        .when(!primary, |d| {
            d.text_color(rgb(TEXT_FAINT))
                .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT)))
        })
        .child(label.into())
}

fn ghost_btn(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button(id, label, false)
}

fn primary_btn(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    button(id, label, true)
}

fn danger_btn(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1p5()
        .rounded(px(7.))
        .cursor_pointer()
        .text_size(px(13.))
        .bg(rgb(DANGER))
        .text_color(rgb(0xffffff))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|s| s.bg(rgb(0xa93226)))
        .child(label.into())
}

fn label_text(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(rgb(TEXT_SOFT))
        .child(text.into())
}

fn modal_backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(OVERLAY))
        .occlude()
}

fn modal_card() -> Div {
    div()
        .bg(rgb(BG))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(BORDER))
        .p_6()
        .flex()
        .flex_col()
        .gap_3()
}

// ------------------------------------------------------------------ drag

/// Column widths of the three-pane shell: sidebar, note list.
const SIDEBAR_W: f32 = 232.;
const NOTE_LIST_W: f32 = 320.;
const SIDEBAR_MIN_W: f32 = 160.;
const SIDEBAR_MAX_W: f32 = 420.;
const NOTE_LIST_MIN_W: f32 = 220.;
const NOTE_LIST_MAX_W: f32 = 520.;
const WORKSPACE_MIN_W: f32 = 320.;

/// Appearance of the dividers between the shell columns. The resting hairline
/// is each panel's own right border, so only the hover/drag pill is painted
/// on top of it (centred on the boundary, straddling the two panels).
fn column_divider_appearance() -> ResizeHandleRenderer {
    Rc::new(|handle, _window, _cx| {
        let (height, opacity) = match handle.state() {
            ResizeHandleState::Idle => (px(0.), 0.),
            ResizeHandleState::Hovered => (px(20.), 0.35),
            ResizeHandleState::Pressed => (px(28.), 0.6),
            ResizeHandleState::Dragging => (px(44.), 0.9),
        };
        Some(
            div()
                .flex_none()
                .flex()
                .w(px(1.))
                .h_full()
                .items_center()
                .when(height > px(0.), |line| {
                    line.child(
                        div()
                            .flex_none()
                            .w(px(3.))
                            .h(height)
                            .ml(px(-1.))
                            .rounded(px(1.5))
                            .bg(rgb(ACCENT))
                            .opacity(opacity),
                    )
                })
                .into_any_element(),
        )
    })
}

#[derive(Clone)]
pub struct NoteDrag {
    pub id: String,
    pub title: String,
}

pub struct DragPreview {
    pub title: String,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded(px(6.))
            .bg(rgb(ACCENT))
            .text_color(rgb(0xffffff))
            .text_size(px(12.))
            .child(self.title.clone())
    }
}

// ------------------------------------------------------------------ render

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("app-root")
            .relative()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(FONT_CJK)
            .text_size(px(14.))
            .on_action(cx.listener(|this, _: &NewNote, window, cx| this.new_note(window, cx)))
            .on_action(cx.listener(|this, _: &SaveAndSync, window, cx| {
                this.flush_save(window, cx);
                this.sync_from_sidebar(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                window.focus(&this.search_input.focus_handle(cx), cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleMode, window, cx| {
                if this.selection != Selection::Trash {
                    this.toggle_view_mode(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| this.quit(window, cx)))
            .on_action(
                cx.listener(|this, _: &ViewSource, window, cx| this.menu_view_source(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ViewWysiwyg, window, cx| this.menu_view_wysiwyg(window, cx)),
            )
            .on_action(cx.listener(|this, _: &SyncNow, window, cx| this.menu_sync_now(window, cx)))
            .on_action(
                cx.listener(|this, _: &SyncPreview, window, cx| this.menu_sync_preview(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SyncSettings, window, cx| {
                    this.menu_sync_settings(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &About, window, cx| this.menu_about(window, cx)));

        let content = if self.bootstrap.is_none() {
            self.render_loading()
        } else if !self.bootstrap.as_ref().is_some_and(|b| b.ok) {
            self.render_bootstrap_error(cx)
        } else if self
            .stats
            .as_ref()
            .is_some_and(|s| s.notes == 0 && s.folders == 0)
        {
            self.render_empty_library(cx)
        } else {
            self.render_shell(window, cx)
        };

        let mut overlays: Vec<AnyElement> = Vec::new();
        self.render_modal(&mut overlays, window, cx);
        self.render_toasts(&mut overlays, cx);

        root.child(content).children(overlays)
    }
}

impl AppView {
    fn render_loading(&self) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0xf1f4fa))
            .text_color(rgb(TEXT_SOFT))
            .child("正在读取 Joplin 数据库…")
            .into_any_element()
    }

    fn render_bootstrap_error(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let error = self
            .bootstrap
            .as_ref()
            .and_then(|b| b.error.clone())
            .unwrap_or_else(|| "未知错误".into());
        let data_dir = self
            .bootstrap
            .as_ref()
            .map(|b| b.data_dir.clone())
            .unwrap_or_default();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0xf1f4fa))
            .child(
                modal_card()
                    .w(px(480.))
                    .items_center()
                    .text_center()
                    .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child("Joplin RS"))
                    .child(div().child("无法打开本地笔记库。"))
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .bg(rgb(0xf1f4fa))
                            .text_size(px(12.))
                            .child(error),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_FAINT))
                            .child(format!("数据目录：{data_dir}")),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(TEXT_FAINT))
                            .child("本应用只从 WebDAV 读取数据，本地库为空时会自动重建。若该目录被占用或不可写，请检查权限后重试。"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .mt_2()
                            .child(primary_btn("reload-bootstrap", "重新加载").on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| {
                                    this.boot(window, cx);
                                },
                            )))
                            .child(ghost_btn("quit-bootstrap", "退出").on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| this.quit(window, cx),
                            ))),
                    ),
            )
            .into_any_element()
    }

    fn render_empty_library(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let data_dir = self
            .bootstrap
            .as_ref()
            .map(|b| b.data_dir.clone())
            .unwrap_or_default();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0xf1f4fa))
            .child(
                modal_card()
                    .w(px(480.))
                    .items_center()
                    .text_center()
                    .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child("Joplin RS"))
                    .child(
                        div().child(
                            "本地笔记库是空的。本应用只从 WebDAV 读取数据，配置同步后会自动下载全部笔记与附件。",
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_SOFT))
                            .child("1. 填写 WebDAV 地址、用户名与密码")
                            .child("2. 「测试连接」确认可访问")
                            .child("3. 「立即同步」把云端笔记拉到本地"),
                    )
                    .child(
                        primary_btn("open-sync-setup", "配置 WebDAV 同步").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.open_sync_dialog(window, cx);
                            },
                        )),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(TEXT_FAINT))
                            .child(format!("数据目录：{data_dir}")),
                    ),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------ shell

    fn render_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let sidebar = self.render_sidebar(cx);
        let list = self.render_note_list(cx);
        let workspace = self.render_workspace(window, cx);
        // Three columns separated by draggable dividers. The two side columns
        // keep their width when the window resizes; the workspace takes the
        // remaining space.
        let body = h_resizable("shell-columns")
            .with_handle_appearance(column_divider_appearance())
            .child(
                resizable_panel()
                    .size(px(SIDEBAR_W))
                    .size_range(px(SIDEBAR_MIN_W)..px(SIDEBAR_MAX_W))
                    .fixed()
                    .child(sidebar),
            )
            .child(
                resizable_panel()
                    .size(px(NOTE_LIST_W))
                    .size_range(px(NOTE_LIST_MIN_W)..px(NOTE_LIST_MAX_W))
                    .fixed()
                    .child(list),
            )
            .child(
                resizable_panel()
                    .size_range(px(WORKSPACE_MIN_W)..Pixels::MAX)
                    .child(workspace),
            );
        let mut shell = div().size_full().flex().flex_col();
        // On Windows/Linux gpui does not draw the platform menu bar; the
        // in-app AppMenuBar renders the same menus at the top of the window.
        #[cfg(not(target_os = "macos"))]
        {
            shell = shell.child(
                div()
                    .h(px(24.))
                    .w_full()
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(BG))
                    .px_1()
                    // gpui-component's small menu buttons draw at `text_sm`
                    // (14px with the default rem); Windows menus use 12px.
                    .child(crate::rem::fixed(
                        crate::rem::rem_for_font(12.),
                        self.menu_bar.clone(),
                    )),
            );
        }
        shell
            .child(div().flex_1().min_h_0().w_full().flex().child(body))
            .into_any_element()
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let total = self.stats.as_ref().map(|s| s.notes).unwrap_or(0);
        let trash_count = self.stats.as_ref().map(|s| s.trash_notes).unwrap_or(0);
        let weak = cx.entity().downgrade();

        let mut nav = div()
            .id("sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pt(px(12.))
            .pb(px(20.))
            .flex()
            .flex_col();

        // 全部笔记
        let all_active = self.selection == Selection::All;
        nav = nav.child(
            side_row("nav-all", all_active)
                .child(nav_icon("▤", 13.))
                .child(div().flex_1().min_w_0().truncate().child("全部笔记"))
                .child(side_count(total))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.select(Selection::All, window, cx)
                })),
        );

        // 笔记本 section head
        nav = nav.child(
            side_section_head("笔记本").child(
                div()
                    .id("new-folder-btn")
                    .size(px(24.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(16.))
                    .line_height(px(16.))
                    .text_color(rgb(SIDE_TEXT_SOFT))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SIDE_HOVER)).text_color(rgb(SIDE_ACCENT)))
                    .child("＋")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.folder_input
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        this.modal = Modal::NewFolder { parent_id: String::new() };
                        cx.notify();
                    })),
            ),
        );

        for (folder, depth, has_children) in visible_folders(&self.folders, &self.expanded) {
            let active = self.selection == Selection::Folder(folder.id.clone());
            let is_expanded = self.expanded.contains(&folder.id);
            let fid = folder.id.clone();
            let fid2 = folder.id.clone();
            let title = if folder.title.is_empty() { "（未命名）".to_string() } else { folder.title.clone() };
            let arrow_fid = folder.id.clone();
            let row = side_row(format!("folder-{}", folder.id), active)
                .pl(px(12. + depth as f32 * 14.))
                .child(
                    div()
                        .id(format!("folder-arrow-{}", folder.id))
                        .w(px(12.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(rgb(SIDE_TEXT_FAINT))
                        .when(!has_children, |d| d.opacity(0.4))
                        .cursor_pointer()
                        .child(if has_children {
                            if is_expanded { "▾" } else { "▸" }
                        } else {
                            "·"
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            if !arrow_fid.is_empty() {
                                if this.expanded.contains(&arrow_fid) {
                                    this.expanded.remove(&arrow_fid);
                                } else {
                                    this.expanded.insert(arrow_fid.clone());
                                }
                            }
                            this.select(Selection::Folder(arrow_fid.clone()), window, cx);
                        })),
                )
                .child(div().flex_1().min_w_0().truncate().child(title))
                .when(folder.note_count > 0, |d| d.child(side_count(folder.note_count)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(Selection::Folder(fid.clone()), window, cx)
                }))
                .on_drop({
                    let weak = weak.clone();
                    let fid_drop = fid2.clone();
                    move |drag: &NoteDrag, window, cx| {
                        let weak = weak.clone();
                        let fid_drop = fid_drop.clone();
                        let _ = weak.update(cx, |this, cx| {
                            this.move_note(&drag.id, &fid_drop, window, cx);
                        });
                    }
                });
            nav = nav.child(row);
        }

        // 回收站
        let trash_active = self.selection == Selection::Trash;
        nav = nav.child(
            side_row("nav-trash", trash_active)
                .mt(px(3.))
                .when(!trash_active, |d| d.font_weight(FontWeight::MEDIUM))
                .child(nav_emoji(ICON_TRASH))
                .child(div().flex_1().min_w_0().truncate().child("回收站"))
                .when(trash_count > 0, |d| d.child(side_count(trash_count)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.select(Selection::Trash, window, cx)
                }))
                .context_menu({
                    let weak = weak.clone();
                    move |menu, _, _| {
                        let weak = weak.clone();
                        menu.item(
                            markdown_editor_popup_item("清空回收站", true).on_click(move |_, _, cx| {
                                let weak = weak.clone();
                                let _ = weak.update(cx, |this, cx| {
                                    let count = this.stats.as_ref().map(|s| s.trash_notes).unwrap_or(0);
                                    if count == 0 {
                                        this.notice = Some("回收站已经是空的".into());
                                    } else {
                                        this.modal = Modal::ConfirmEmptyTrash(count as usize);
                                    }
                                    cx.notify();
                                });
                            }),
                        )
                    }
                }),
        );

        // 标签
        if !self.tags.is_empty() {
            nav = nav.child(side_section_head("标签"));
            for tag in self.tags.clone() {
                let active = self.selection == Selection::Tag(tag.id.clone());
                let tid = tag.id.clone();
                nav = nav.child(
                    side_row(format!("tag-{}", tag.id), active)
                        .child(nav_icon("#", 13.))
                        .child(div().flex_1().min_w_0().truncate().child(tag.title.clone()))
                        .child(side_count(tag.note_count))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.select(Selection::Tag(tid.clone()), window, cx)
                        })),
                );
            }
        }

        // 底部：同步
        let configured = self.sync.status.as_ref().is_some_and(|s| s.configured);
        let busy = self.sync.busy;
        let feed = self.sync.feed.join("。");

        let sync_color = if busy {
            SIDE_ACCENT
        } else if configured {
            SIDE_TEXT_SOFT
        } else {
            SIDE_TEXT_FAINT
        };
        let footer = div()
            .flex_none()
            .pl(px(10.))
            .pr(px(8.))
            .pt(px(7.))
            .pb(px(8.))
            .border_t_1()
            .border_color(hsla(0., 0., 1., 0.08))
            .bg(rgb(0x171c25))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .id("sync-btn")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(sync_color))
                    .hover(|s| s.bg(hsla(0., 0., 1., 0.07)).text_color(rgb(SIDE_TEXT)))
                    .child("⟳")
                    .child(if busy { "同步中" } else { "同步" })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.sync_from_sidebar(window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            this.open_sync_dialog(window, cx);
                        }),
                    )
                    .context_menu({
                        let weak = weak.clone();
                        move |menu, _, _| {
                            let w1 = weak.clone();
                            let w2 = weak.clone();
                            let w3 = weak.clone();
                            menu.item(
                                markdown_editor_popup_item("立即同步", false).on_click(move |_, window, cx| {
                                    let _ = w1.update(cx, |this, cx| this.sync_now(false, window, cx));
                                }),
                            )
                            .item(
                                markdown_editor_popup_item("预演同步（不写入）", false).on_click(move |_, window, cx| {
                                    let _ = w2.update(cx, |this, cx| this.sync_now(true, window, cx));
                                }),
                            )
                            .item(
                                markdown_editor_popup_item("同步设置…", false).on_click(move |_, window, cx| {
                                    let _ = w3.update(cx, |this, cx| this.open_sync_dialog(window, cx));
                                }),
                            )
                        }
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(10.5))
                    .line_height(relative(1.5))
                    .text_color(rgb(SIDE_TEXT_SOFT))
                    .child(feed),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG_SIDE))
            .border_r_1()
            .border_color(rgb(SIDE_BORDER))
            .text_color(rgb(SIDE_TEXT))
            .debug_selector(|| "shell-sidebar".into())
            .child(nav)
            .child(footer)
            .into_any_element()
    }

    fn render_note_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let trash = self.selection == Selection::Trash;
        let active_id = self.active.as_ref().map(|n| n.id.clone());
        let weak = cx.entity().downgrade();

        let search_val = self.search_input.read(cx).value().to_string();
        let head = div()
            .flex_none()
            .h(px(56.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(BORDER_SOFT))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(84.))
                    .h(px(27.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(rgb(BG))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .absolute()
                            .left(px(6.))
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .text_size(px(15.))
                            .line_height(px(15.))
                            .text_color(rgb(TEXT_FAINT))
                            .child("⌕"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(24.))
                            .pr(px(22.))
                            .child(
                                Input::new(&self.search_input)
                                    .appearance(false)
                                    .bordered(false)
                                    .text_size(px(12.))
                                    .px(px(0.))
                                    .py(px(0.))
                                    .h(px(25.)),
                            ),
                    )
                    .when(!search_val.is_empty(), |d| {
                        d.child(
                            div()
                                .id("clear-search")
                                .absolute()
                                .right(px(5.))
                                .top(px(5.5))
                                .size(px(16.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(14.))
                                .line_height(px(14.))
                                .text_color(rgb(TEXT_FAINT))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT)))
                                .child("×")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.search_input
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    let _ = cx;
                                    let _ = window;
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .id("new-note-btn")
                    .flex_none()
                    .h(px(27.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(rgb(ACCENT_SOFT))
                    .text_color(rgb(ACCENT))
                    .when(!trash, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT)).text_color(rgb(0xffffff)))
                    })
                    .when(trash, |d| d.opacity(0.45))
                    .child("＋ 新建笔记")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.selection != Selection::Trash {
                            this.new_note(window, cx);
                        }
                    })),
            );

        let mut scroll = div()
            .id("note-list-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .py(px(8.))
            .flex()
            .flex_col();

        if self.notes.is_empty() {
            scroll = scroll.child(
                div()
                    .px(px(10.))
                    .py(px(40.))
                    .flex()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(rgb(TEXT_FAINT))
                    .child(if trash { "回收站是空的" } else { "这里还没有笔记" }),
            );
        }

        for note in &self.notes {
            let is_active = active_id.as_deref() == Some(note.id.as_str());
            let note_for_menu = note.clone();
            let note_for_click = note.clone();
            let note_for_drag = note.clone();
            let title = if note.title.is_empty() { "无标题笔记".to_string() } else { note.title.clone() };
            let icon = if note.todo_completed != 0 {
                "☑ "
            } else if note.is_todo != 0 {
                "☐ "
            } else {
                ""
            };
            let time_label = if trash {
                format!("删除于 {}", format_card_time(if note.deleted_time != 0 { note.deleted_time } else { note.updated_time }))
            } else {
                format_card_time(note.updated_time)
            };
            let excerpt = if note.excerpt.is_empty() { "空白笔记".to_string() } else { note.excerpt.clone() };
            let card = div()
                .id(format!("note-card-{}", note.id))
                .w_full()
                .flex_none()
                .px(px(12.))
                .py(px(10.))
                .mb(px(4.))
                .rounded(px(7.))
                .border_1()
                .border_color(hsla(0., 0., 0., 0.))
                .cursor_pointer()
                .flex()
                .flex_col()
                .when(is_active, |d| {
                    d.bg(rgb(0xffffff))
                        .border_color(rgb(NOTE_CARD_BORDER))
                        .shadow(vec![
                            BoxShadow::new(px(0.), px(1.), rgba(0x1d4ed81a).into()).blur_radius(px(4.)),
                        ])
                })
                .when(!is_active, |d| d.hover(|s| s.bg(rgb(BG_HOVER))))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(if trash { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD })
                                .when(trash, |d| d.text_color(rgb(TEXT_SOFT)))
                                .child(format!("{icon}{title}")),
                        )
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(px(10.5))
                                .text_color(rgb(TEXT_FAINT))
                                .child(time_label),
                        ),
                )
                .child(
                    div()
                        .mt(px(5.))
                        .text_size(px(11.5))
                        .line_height(relative(1.55))
                        .text_color(rgb(TEXT_FAINT))
                        .line_clamp(2)
                        .child(excerpt),
                )
                .on_click({
                    let weak = weak.clone();
                    move |_: &ClickEvent, window, cx| {
                        let weak = weak.clone();
                        let note = note_for_click.clone();
                        let _ = weak.update(cx, |this, cx| {
                            if this.selection == Selection::Trash {
                                this.open_trash_note(&note.id, window, cx);
                            } else {
                                this.open_note(&note.id, window, cx);
                            }
                        });
                    }
                })
                .when(!trash, |d| {
                    d.on_drag(
                        NoteDrag {
                            id: note_for_drag.id.clone(),
                            title: title.clone(),
                        },
                        |drag, _, _, cx| {
                            cx.new(|_| DragPreview {
                                title: drag.title.clone(),
                            })
                        },
                    )
                })
                .context_menu({
                    let weak = weak.clone();
                    move |menu, _, _| {
                        let weak = weak.clone();
                        let weak2 = weak.clone();
                        let note = note_for_menu.clone();
                        let note2 = note_for_menu.clone();
                        if trash {
                            menu.item(
                                markdown_editor_popup_item("恢复笔记", false).on_click(move |_, window, cx| {
                                    let weak = weak.clone();
                                    let note = note.clone();
                                    let _ = weak.update(cx, |this, cx| this.restore_note(note, window, cx));
                                }),
                            )
                            .item(
                                markdown_editor_popup_item("永久删除笔记", true).on_click(move |_, _, cx| {
                                    let weak = weak2.clone();
                                    let note = note2.clone();
                                    let _ = weak.update(cx, |this, cx| {
                                        this.modal = Modal::ConfirmPurgeNote(note);
                                        cx.notify();
                                    });
                                }),
                            )
                        } else {
                            menu.item(
                                markdown_editor_popup_item("导出为 PDF", false).on_click(move |_, window, cx| {
                                    let weak = weak.clone();
                                    let note = note.clone();
                                    let _ = weak.update(cx, |this, cx| this.export_pdf_for(note, window, cx));
                                }),
                            )
                            .item(
                                markdown_editor_popup_item("删除笔记", true).on_click(move |_, _, cx| {
                                    let weak = weak2.clone();
                                    let note = note2.clone();
                                    let _ = weak.update(cx, |this, cx| {
                                        this.modal = Modal::ConfirmDelete(note);
                                        cx.notify();
                                    });
                                }),
                            )
                        }
                    }
                });
            scroll = scroll.child(card);
        }

        let count_label = if !search_val.is_empty() {
            format!("找到 {} 篇", self.notes.len())
        } else if trash {
            format!("共 {} 篇已删除", self.notes.len())
        } else {
            format!("共 {} 篇笔记", self.notes.len())
        };
        let foot = div()
            .flex_none()
            .h(px(28.))
            .px(px(12.))
            .border_t_1()
            .border_color(rgb(BORDER_SOFT))
            .bg(rgb(BG_LIST))
            .flex()
            .items_center()
            .text_size(px(11.5))
            .text_color(rgb(TEXT_FAINT))
            .child(count_label);

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG_LIST))
            .border_r_1()
            .border_color(rgb(BORDER))
            .debug_selector(|| "shell-notelist".into())
            .child(head)
            .child(scroll)
            .child(foot)
            .into_any_element()
    }

    // ------------------------------------------------------------ workspace

    fn render_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let trash = self.selection == Selection::Trash;
        let Some(active) = self.active.clone() else {
            return div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .bg(rgb(BG))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(
                            img(ImageSource::Image(home_app_icon()))
                                .size(px(56.))
                                .flex_none(),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(TEXT_FAINT))
                                .child(home_app_label()),
                        ),
                )
                .into_any_element();
        };

        let folder_name = self
            .folders
            .iter()
            .find(|f| f.id == active.parent_id)
            .map(|f| f.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "未归入笔记本".into());

        // Header
        let checked = self.view_mode == ViewMode::Source;
        let mut meta = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.5))
            .text_color(rgb(TEXT_FAINT))
            .whitespace_nowrap()
            .max_w(relative(0.42))
            .overflow_hidden();
        if trash {
            meta = meta
                .child(
                    div()
                        .self_center()
                        .px(px(7.))
                        .py(px(1.))
                        .rounded(px(10.))
                        .bg(rgb(0xfbeedb))
                        .text_color(rgb(0x9a642b))
                        .text_size(px(10.5))
                        .line_height(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .child(meta_icon(ICON_TRASH, 11., 0x9a642b))
                                .child("回收站 · 只读"),
                        ),
                )
                .child(div().opacity(0.55).child("·"));
        }
        meta = meta
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(1.))
                    .max_w(px(190.))
                    .child(meta_icon(ICON_BOOK, 13., TEXT_FAINT))
                    .child(div().min_w_0().truncate().child(folder_name)),
            )
            .child(div().opacity(0.55).child("·"))
            .child(format!("更新于 {}", format_updated(active.updated_time)));

        let has_outline = self.rendered.as_ref().is_some_and(|r| !r.outline.is_empty());
        let outline_trigger = !trash && has_outline;
        let title_row = div()
            .flex()
            .items_center()
            .gap(px(18.))
            .child(
                // The note title doubles as the outline trigger: clicking it
                // unfolds the outline below the header, and the stored bounds
                // let the open drawer tell an outside click from a toggle.
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .pl(px(4.))
                    .pr(px(8.))
                    .py(px(4.))
                    .rounded(px(8.))
                    .on_children_prepainted({
                        let bounds = self.title_trigger_bounds.clone();
                        move |children, _window, _cx| {
                            let mut union: Option<Bounds<Pixels>> = None;
                            for child in children {
                                union = Some(match union {
                                    Some(u) => u.union(&child),
                                    None => child,
                                });
                            }
                            if let Some(u) = union {
                                bounds.set(Some(u));
                            }
                        }
                    })
                    .id("note-title-trigger")
                    .when(outline_trigger, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(ACCENT_SOFT)))
                            .when(self.outline_open, |d| d.bg(rgb(ACCENT_SOFT)))
                            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                                if this.title_trigger_hovered != *hovered {
                                    this.title_trigger_hovered = *hovered;
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                                    this.toggle_outline(ev.position.x, cx);
                                }),
                            )
                    })
                    .when(outline_trigger, |d| {
                        d.child(meta_icon(
                            ICON_CHEVRON_DOWN,
                            15.,
                            if self.outline_open || self.title_trigger_hovered {
                                ACCENT
                            } else {
                                TEXT_FAINT
                            },
                        ))
                    })
                    .child(
                        Input::new(&self.title_input)
                            .appearance(false)
                            .bordered(false)
                            .disabled(trash)
                            .text_size(px(23.))
                            .font_weight(FontWeight(650.))
                            .px(px(0.))
                            .py(px(0.))
                            .h(px(32.))
                            .flex_1()
                            .min_w_0(),
                    ),
            )
            .child(meta)
            .when(!trash, |d| {
                d.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("mode-switch")
                                .relative()
                                .w(px(36.))
                                .h(px(21.))
                                .rounded(px(11.))
                                .bg(rgb(if checked { ACCENT } else { 0xccd6e5 }))
                                .cursor_pointer()
                                .when(checked, |d| d.hover(|s| s.bg(rgb(0x1a45c0))))
                                .when(!checked, |d| d.hover(|s| s.bg(rgb(0xbfcbdd))))
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(2.))
                                        .left(px(if checked { 21. } else { 2. }))
                                        .size(px(17.))
                                        .rounded(px(9.))
                                        .bg(rgb(0xffffff))
                                        .shadow(vec![BoxShadow::new(
                                            px(0.),
                                            px(1.),
                                            rgba(0x17255447).into(),
                                        )
                                        .blur_radius(px(2.))]),
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.toggle_view_mode(window, cx);
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(TEXT_FAINT))
                                .child("源码模式"),
                        ),
                )
            });

        let mut header = div()
            .flex_none()
            .h(px(56.))
            .px(px(28.))
            .flex()
            .flex_col()
            .justify_center()
            .border_b_1()
            .border_color(rgb(BORDER_SOFT))
            .child(title_row);
        if !active.tags.is_empty() {
            let tags = active
                .tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join("  ");
            header = header.child(
                div()
                    .mt(px(3.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .line_height(px(14.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.5))
                            .text_color(rgb(ACCENT))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(tags),
                    ),
            );
        }

        // Body
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(self.render_editor_body(trash, window, cx));

        let mut workspace = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .on_children_prepainted({
                let bounds = self.workspace_bounds.clone();
                move |children, _window, _cx| {
                    if let Some(child) = children.first() {
                        bounds.set(Some(*child));
                    }
                }
            })
            .child(header)
            .child(body)
            .child(self.render_status_bar(cx));
        if self.outline_open && !trash && has_outline {
            workspace = workspace.child(self.render_outline_panel(window, cx));
        }
        workspace.into_any_element()
    }

    /// The drawer that unfolds below the note title: its height follows the
    /// heading list (capped above the status bar, scrolling when longer) and
    /// it stays open until the title is clicked again, an item is chosen, or
    /// the pointer presses anywhere outside it.
    fn render_outline_panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let outline: Vec<(u8, String, usize)> = self
            .rendered
            .as_ref()
            .map(|r| {
                r.outline
                    .iter()
                    .enumerate()
                    .map(|(i, item)| (item.level, item.text.clone(), i))
                    .collect()
            })
            .unwrap_or_default();
        let height = outline_panel_height(outline.len(), window.viewport_size().height);
        let left = match (self.outline_anchor_x, self.workspace_bounds.get()) {
            (Some(x), Some(wb)) => outline_panel_left(x, wb.origin.x, wb.size.width),
            _ => px(0.),
        };
        // The editor paints its gutter handles (and the toggle) through
        // `deferred` overlays, so the drawer has to be deferred as well and
        // with a higher priority to stay above them while it is open.
        deferred(
            div()
                .id("outline-panel")
            .occlude()
            .absolute()
            .left(left)
            .top(px(OUTLINE_TOP))
            .w(px(OUTLINE_W))
            .h(height)
            .pt(px(OUTLINE_PAD_TOP))
            .pb(px(OUTLINE_PAD_BOTTOM))
            .pl(px(16.))
            .pr(px(12.))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(BORDER_SOFT))
            .bg(rgba(0xfdfefff7))
            .shadow(vec![
                BoxShadow::new(px(0.), px(6.), rgba(0x1725541f).into()).blur_radius(px(24.)),
                BoxShadow::new(px(0.), px(2.), rgba(0x1725540d).into()).blur_radius(px(6.)),
            ])
            .overflow_y_scroll()
            .on_mouse_down_out({
                let title_bounds = self.title_trigger_bounds.clone();
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    // Clicks on the title toggle the drawer themselves; any
                    // other press outside dismisses it.
                    let on_title = title_bounds
                        .get()
                        .is_some_and(|bounds| bounds.contains(&window.mouse_position()));
                    if !on_title {
                        this.close_outline(cx);
                    }
                })
            })
            .child(
                div()
                    .h(px(16.))
                    .mb(px(8.))
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT_FAINT))
                    .child("大纲"),
            )
                .children(outline.into_iter().map(|(level, text, index)| {
                    self.outline_item(level, text, index, cx)
                })),
        )
        .with_priority(2)
        .into_any_element()
    }

    fn outline_item(
        &self,
        level: u8,
        text: String,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = if text.is_empty() { "（无标题）".to_string() } else { text };
        let pad_left = match level {
            0 | 1 => 5.,
            2 => 14.,
            3 => 22.,
            4 => 30.,
            5 => 38.,
            _ => 46.,
        };
        div()
            .id(("outline-item", index))
            .h(px(OUTLINE_ITEM_H))
            .w_full()
            .flex()
            .items_center()
            .pl(px(pad_left))
            .pr(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgba(0x00000000))
            .cursor_pointer()
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(if level <= 1 { TEXT } else { TEXT_SOFT }))
            .when(level <= 1, |d| d.font_weight(FontWeight::SEMIBOLD))
            .hover(|s| {
                s.bg(rgb(0xdbe7fb))
                    .border_color(rgb(0xb4c9f2))
                    .text_color(rgb(ACCENT))
            })
            .child(div().flex_1().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.jump_to_outline(index, window, cx);
            }))
            .into_any_element()
    }

    fn render_editor_body(&mut self, trash: bool, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(active) = self.active.clone() else {
            return div().into_any_element();
        };
        if trash {
            let images = self.images.clone();
            let weak = cx.entity().downgrade();
            return div()
                .size_full()
                .overflow_hidden()
                .child(
                    div().id("trash-scroll").size_full().overflow_y_scroll().child(
                        div()
                            .w_full()
                            .px(px(36.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(860.))
                                    .px(px(34.))
                                    .pt(px(20.))
                                    .pb(px(120.))
                                    .font(crate::syntax::body_font())
                                    .text_size(px(16.))
                                    .line_height(relative(1.6))
                                    .text_color(rgb(0x333333))
                                    .child(
                                        gpui_kit::base::text::TextView::markdown(
                                            "trash-preview",
                                            active.body.clone(),
                                        )
                                        .selectable(true)
                                        .scrollable(true)
                                        .image_source(move |uri| images.resolve(&uri.to_string()))
                                        .on_link_click(move |url, _, window, cx| {
                                            let weak = weak.clone();
                                            let target = url.to_string();
                                            let _ = weak.update(cx, |this, cx| {
                                                this.open_in_trash_preview(target.clone(), window, cx);
                                            });
                                        }),
                                    ),
                            ),
                    ),
                )
                .into_any_element();
        }
        match self.view_mode {
            ViewMode::Source => {
                let Some(ed) = self.source_editor.clone() else {
                    return div().into_any_element();
                };
                div()
                    .size_full()
                    .px_6()
                    .py_4()
                    .child(Editor::new(&ed).h_full())
                    .into_any_element()
            }
            ViewMode::Wysiwyg => {
                let Some(ed) = self.wysiwyg_editor.clone() else {
                    return div().into_any_element();
                };
                let images = self.images.clone();
                let scroll = self.editor_scroll.clone();
                let banner = self.roundtrip_notice.clone().map(|text| {
                    let readonly = self.roundtrip_readonly;
                    let weak = cx.entity().downgrade();
                    div()
                        .id("roundtrip-banner")
                        .flex_none()
                        .px_6()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_size(px(12.5))
                        .border_b_1()
                        .border_color(rgb(if readonly { 0xf0d9a8 } else { BORDER }))
                        .bg(rgb(if readonly { 0xfff7e6 } else { ACCENT_SOFT }))
                        .text_color(rgb(if readonly { 0x7a4a06 } else { TEXT }))
                        .child(div().flex_1().child(text))
                        .when(readonly, |d| {
                            d.child(
                                div()
                                    .id("roundtrip-to-source")
                                    .flex_none()
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(rgb(0xe2c58b))
                                    .bg(rgb(BG))
                                    .text_color(rgb(TEXT))
                                    .hover(|s| s.bg(rgb(BG_HOVER)))
                                    .child("切到源码")
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        let weak = weak.clone();
                                        let _ = weak.update(cx, |this, cx| {
                                            this.set_view_mode(ViewMode::Source, window, cx);
                                        });
                                    }),
                            )
                        })
                });
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .when_some(banner, |d, b| d.child(b))
                    .child(
                        div()
                            .id("wysiwyg-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .child(
                                // Mirrors the WebView layout: a 36px host
                                // padding around a centred 860px column with
                                // its own 34px page padding (also leaves room
                                // for the gutter `+` / drag handle).
                                div()
                                    .id("wysiwyg-editor")
                                    .w_full()
                                    .px(px(36.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .context_menu(editor_context_menu(ed.clone()))
                                    .child(
                                        div()
                                            .w_full()
                                            .max_w(px(860.))
                                            .px(px(34.))
                                            .pt(px(20.))
                                            .pb(px(120.))
                                            .child(
                                                markdown_editor::BlockEditor::new(&ed)
                                                    .font(crate::syntax::body_font())
                                                    .text_size(px(16.))
                                                    .line_height(relative(1.6))
                                                    .text_color(rgb(0x333333))
                                                    .image_source(move |uri| {
                                                        images.resolve(&uri.to_string())
                                                    }),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let trash = self.selection == Selection::Trash;
        let status_text = if self.status == SaveStatus::Saving {
            "保存中…"
        } else if self.status == SaveStatus::Dirty {
            "未保存"
        } else if trash {
            "只读"
        } else if self.roundtrip_readonly && self.view_mode == ViewMode::Wysiwyg {
            "只读保护"
        } else {
            "已保存"
        };
        let dot_color = match self.status {
            SaveStatus::Saved => 0x4c8b5a,
            SaveStatus::Dirty => 0xd98b1f,
            SaveStatus::Saving => 0x3b82f6,
        };
        let (words, chars) = self
            .rendered
            .as_ref()
            .map(|r| (r.word_count, r.char_count))
            .unwrap_or((0, 0));
        let sync_text = if self.sync.busy {
            "正在同步…".to_string()
        } else if let Some(ts) = self.sync.status.as_ref().map(|s| s.last_sync_at).filter(|t| *t > 0) {
            format!("上次同步 {}", format_sync_stamp(ts))
        } else {
            "尚未同步".to_string()
        };
        let version = self
            .bootstrap
            .as_ref()
            .map(|b| b.version.clone())
            .unwrap_or_else(|| "—".into());
        let _ = cx;
        // The editor paints hover handles, code-block buttons and popup menus
        // through `deferred` overlays in window coordinates; those can escape
        // the scroll viewport and land on the status bar. Painting the bar as
        // a deferred layer above editor chrome (1) and the outline drawer (2)
        // keeps it on top, and `occlude` stops clicks from reaching hidden
        // controls underneath.
        deferred(
            div()
                .occlude()
                .flex_none()
                .h(px(28.))
                .px_4()
                .border_t_1()
                .border_color(rgb(BORDER_SOFT))
                .bg(rgb(BG))
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(11.5))
                .text_color(rgb(TEXT_FAINT))
                .child(div().size(px(7.)).rounded_full().bg(rgb(dot_color)))
                .child(status_text)
                .child("·")
                .child(format!("{words} 词"))
                .child("·")
                .child(format!("{chars} 字符"))
                .child(div().flex_1())
                .child(sync_text)
                .child("·")
                .child(format!("v{version}")),
        )
        .with_priority(LAYER_STATUS_BAR)
        .into_any_element()
    }

    // ------------------------------------------------------------ modals

    fn render_toasts(&mut self, out: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        if let Some(err) = self.error.clone() {
            let weak = this.clone();
            let toast = div()
                .id("toast-error")
                .absolute()
                .right(px(18.))
                .bottom(px(44.))
                .max_w(px(460.))
                .px_4()
                .py_2()
                .rounded(px(9.))
                .bg(rgb(0x2b1a1a))
                .text_color(rgb(0xf2dada))
                .text_size(px(12.5))
                .flex()
                .items_center()
                .gap_3()
                .child(format!("⚠ {err}"))
                .child(
                    div()
                        .id("toast-error-close")
                        .cursor_pointer()
                        .child("×")
                        .on_click(move |_: &ClickEvent, _, cx| {
                            let weak = weak.clone();
                            let _ = weak.update(cx, |this, cx| this.clear_error(cx));
                        }),
                );
            out.push(deferred(toast).with_priority(LAYER_TOAST).into_any_element());
        }
        if let Some(notice) = self.notice.clone() {
            let weak = this;
            let toast = div()
                .id("toast-notice")
                .absolute()
                .right(px(18.))
                .bottom(px(if self.error.is_some() { 86. } else { 44. }))
                .max_w(px(460.))
                .px_4()
                .py_2()
                .rounded(px(9.))
                .bg(rgb(0x1f2f24))
                .text_color(rgb(0xd6f0de))
                .text_size(px(12.5))
                .flex()
                .items_center()
                .gap_3()
                .child(format!("✓ {notice}"))
                .child(
                    div()
                        .id("toast-notice-close")
                        .cursor_pointer()
                        .child("×")
                        .on_click(move |_: &ClickEvent, _, cx| {
                            let weak = weak.clone();
                            let _ = weak.update(cx, |this, cx| {
                                this.notice = None;
                                cx.notify();
                            });
                        }),
                );
            out.push(deferred(toast).with_priority(LAYER_TOAST).into_any_element());
        }
    }

    fn render_modal(
        &mut self,
        out: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut modals: Vec<AnyElement> = Vec::new();
        match self.modal.clone() {
            Modal::None => {}
            Modal::Sync => modals.push(self.render_sync_dialog(cx)),
            Modal::About => modals.push(self.render_about(cx)),
            Modal::NewFolder { parent_id } => modals.push(self.render_new_folder(parent_id, cx)),
            Modal::ConfirmDelete(note) => modals.push(self.render_confirm_delete(note, cx)),
            Modal::ConfirmPurgeNote(note) => {
                modals.push(self.render_confirm_purge_note(note, cx))
            }
            Modal::ConfirmEmptyTrash(count) => {
                modals.push(self.render_confirm_empty_trash(count, cx))
            }
            Modal::LinkPrompt { input } => modals.push(self.render_link_prompt(input, cx)),
            Modal::ImageCaptionPrompt { input, .. } => {
                modals.push(self.render_caption_prompt(input, cx))
            }
        }
        // Dialogs must sit above the deferred status bar.
        out.extend(
            modals
                .into_iter()
                .map(|el| deferred(el).with_priority(LAYER_MODAL).into_any_element()),
        );
        let _ = (window, cx);
    }

    fn render_link_prompt(&self, input: Entity<InputState>, cx: &mut Context<Self>) -> AnyElement {
        modal_backdrop("link-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.cancel_prompt(window, cx)),
            )
            .child(
                modal_card()
                    .w(px(440.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("编辑链接"))
                    .child(label_text("填入网址；内部笔记可用 :/笔记ID。留空则移除链接，Enter 确认。"))
                    .child(Input::new(&input))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                ghost_btn("link-cancel", "取消").on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| this.cancel_prompt(window, cx),
                                )),
                            )
                            .child(
                                primary_btn("link-confirm", "确定").on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| this.confirm_link_prompt(window, cx),
                                )),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_caption_prompt(
        &self,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        modal_backdrop("caption-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.cancel_prompt(window, cx)),
            )
            .child(
                modal_card()
                    .w(px(440.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("图片说明"))
                    .child(label_text("作为图片的 alt 文本保存；留空清除说明。Enter 确认。"))
                    .child(Input::new(&input))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                ghost_btn("caption-cancel", "取消").on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| this.cancel_prompt(window, cx),
                                )),
                            )
                            .child(
                                primary_btn("caption-confirm", "确定").on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| this.confirm_caption_prompt(window, cx),
                                )),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let stats = self.stats.clone();
        let last_sync = self.sync.status.as_ref().map(|s| s.last_sync_at).unwrap_or(0);
        let weak = cx.entity().downgrade();
        let row = |k: &'static str, v: String| {
            div()
                .flex()
                .gap_3()
                .text_size(px(12.5))
                .child(div().w(px(84.)).flex_none().text_color(rgb(TEXT_FAINT)).child(k))
                .child(div().flex_1().child(v))
        };
        let (data_dir, work_db, db_bytes, notes, folders, resources) = match &stats {
            Some(s) => (
                s.data_dir.clone(),
                s.work_db.clone(),
                format!("{:.2} MB", s.work_db_bytes as f64 / 1024.0 / 1024.0),
                s.notes.to_string(),
                s.folders.to_string(),
                s.resources.to_string(),
            ),
            None => ("—".into(), "—".into(), "—".into(), "0".into(), "0".into(), "0".into()),
        };
        modal_backdrop("about-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = Modal::None;
                    cx.notify();
                }),
            )
            .child(
                modal_card()
                    .w(px(480.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("关于 Joplin RS"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_SOFT))
                            .child("用 Rust + GPUI 重写的 Joplin 客户端。数据存储、Markdown 渲染、全文搜索、附件读取与 PDF 导出全部由 Rust 侧完成，界面为原生 GPUI 绘制，不再使用 WebView。"),
                    )
                    .child(row("数据源", "WebDAV（唯一来源）".into()))
                    .child(row("数据目录", data_dir))
                    .child(row("数据库", work_db))
                    .child(row("数据库大小", db_bytes))
                    .child(row("内容", format!("{notes} 笔记 · {folders} 笔记本 · {resources} 附件")))
                    .child(row("上次同步", if last_sync > 0 { format_full_time(last_sync) } else { "尚未同步".into() }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(TEXT_FAINT))
                            .child(if cfg!(target_os = "macos") {
                                "快捷键：⌘N 新建 · ⌘S 保存并同步 · ⌘F 搜索 · ⌘E 切换源码 / 打字机"
                            } else {
                                "快捷键：Ctrl+N 新建 · Ctrl+S 保存并同步 · Ctrl+F 搜索 · Ctrl+E 切换源码 / 打字机"
                            }),
                    )
                    .child(
                        div().flex().justify_end().child(
                            primary_btn("about-close", "关闭")
                                .on_click(move |_: &ClickEvent, _, cx| {
                                    let weak = weak.clone();
                                    let _ = weak.update(cx, |this, cx| {
                                        this.modal = Modal::None;
                                        cx.notify();
                                    });
                                }),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_new_folder(&mut self, parent_id: String, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let weak2 = weak.clone();
        modal_backdrop("folder-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = Modal::None;
                    cx.notify();
                }),
            )
            .child(
                modal_card()
                    .w(px(400.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("新建笔记本"))
                    .child(Input::new(&self.folder_input))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                ghost_btn("folder-cancel", "取消").on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.modal = Modal::None;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(primary_btn("folder-create", "创建").on_click(move |_: &ClickEvent, window, cx| {
                                let weak = weak2.clone();
                                let parent_id = parent_id.clone();
                                let _ = weak.update(cx, |this, cx| this.create_folder(parent_id.clone(), window, cx));
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_confirm_delete(&mut self, note: NoteSummary, cx: &mut Context<Self>) -> AnyElement {
        let title = if note.title.is_empty() { "无标题笔记".to_string() } else { note.title.clone() };
        let weak = cx.entity().downgrade();
        modal_backdrop("delete-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = Modal::None;
                    cx.notify();
                }),
            )
            .child(
                modal_card()
                    .w(px(440.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("删除这篇笔记？"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_SOFT))
                            .child(format!("「{title}」会被移入侧边栏底部的回收站，下次同步时同步到云端；需要时可以在回收站里恢复或永久删除。")),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(ghost_btn("delete-cancel", "取消").on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.modal = Modal::None;
                                    cx.notify();
                                },
                            )))
                            .child(danger_btn("delete-confirm", "删除").on_click(move |_: &ClickEvent, window, cx| {
                                let weak = weak.clone();
                                let note = note.clone();
                                let _ = weak.update(cx, |this, cx| {
                                    this.modal = Modal::None;
                                    this.delete_note(note, window, cx);
                                });
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_confirm_purge_note(&mut self, note: NoteSummary, cx: &mut Context<Self>) -> AnyElement {
        let title = if note.title.is_empty() { "无标题笔记".to_string() } else { note.title.clone() };
        let weak = cx.entity().downgrade();
        modal_backdrop("purge-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = Modal::None;
                    cx.notify();
                }),
            )
            .child(
                modal_card()
                    .w(px(440.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("永久删除这篇笔记？"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_SOFT))
                            .child(format!("「{title}」会被彻底删除，下次同步时也会从 WebDAV 移除，此操作无法撤销。")),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(ghost_btn("purge-cancel", "取消").on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.modal = Modal::None;
                                    cx.notify();
                                },
                            )))
                            .child(danger_btn("purge-confirm", "永久删除").on_click(move |_: &ClickEvent, window, cx| {
                                let weak = weak.clone();
                                let note = note.clone();
                                let _ = weak.update(cx, |this, cx| {
                                    this.modal = Modal::None;
                                    this.purge_note(note, window, cx);
                                });
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_confirm_empty_trash(&mut self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        modal_backdrop("empty-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = Modal::None;
                    cx.notify();
                }),
            )
            .child(
                modal_card()
                    .w(px(440.))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child("清空回收站？"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(TEXT_SOFT))
                            .child(format!("回收站中的 {count} 篇笔记会被彻底删除，下次同步时也会从 WebDAV 移除，此操作无法撤销。")),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(ghost_btn("empty-cancel", "取消").on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.modal = Modal::None;
                                    cx.notify();
                                },
                            )))
                            .child(danger_btn("empty-confirm", "清空回收站").on_click(move |_: &ClickEvent, window, cx| {
                                let weak = weak.clone();
                                let _ = weak.update(cx, |this, cx| {
                                    this.modal = Modal::None;
                                    this.empty_trash(window, cx);
                                });
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_sync_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let Some(form) = self.sync_form.as_ref() else {
            return div().into_any_element();
        };

        let url_input = form.url.clone();
        let user_input = form.username.clone();
        let pass_input = form.password.clone();
        let interval_input = form.interval.clone();
        let auto_sync = form.auto_sync;
        let allow_invalid = form.allow_invalid_certs;
        let testing = form.testing;
        let notice = form.notice.clone();
        let local_error = form.local_error.clone();
        let can_test = !testing;

        let mut card = modal_card()
            .id("sync-card")
            .w(px(640.))
            .max_h(px(720.))
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("同步设置 · WebDAV"))
                    .child(
                        div()
                            .id("sync-close")
                            .cursor_pointer()
                            .px_2()
                            .hover(|s| s.text_color(rgb(ACCENT)))
                            .child("×")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.modal = Modal::None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(TEXT_SOFT))
                    .child("与官方 Joplin 客户端使用同一个 WebDAV 目录。本应用只从这里读取数据：全部笔记、笔记本、标签与附件都由同步下载，不读取本机 Joplin 的任何文件。"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label_text("WebDAV 地址"))
                    .child(Input::new(&url_input)),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(label_text("用户名"))
                            .child(Input::new(&user_input)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(label_text("密码"))
                            .child(Input::new(&pass_input)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        Checkbox::new("sync-auto")
                            .checked(auto_sync)
                            .label("自动同步")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(form) = this.sync_form.as_mut() {
                                    form.auto_sync = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(13.))
                            .child("间隔")
                            .child(div().w(px(64.)).child(Input::new(&interval_input)))
                            .child("分钟"),
                    )
                    .child(
                        Checkbox::new("sync-invalid-certs")
                            .checked(allow_invalid)
                            .label("允许自签名证书")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(form) = this.sync_form.as_mut() {
                                    form.allow_invalid_certs = *checked;
                                }
                                cx.notify();
                            })),
                ),
        );

        // last sync meta
        let meta = {
            let cfg = joplin_core::sync::load_config().unwrap_or_default();
            let mut s = format!("上次同步：{}", format_full_time(cfg.last_sync_at));
            if !cfg.last_message.is_empty() {
                s.push_str(" · ");
                s.push_str(&cfg.last_message);
            }
            div().text_size(px(12.)).text_color(rgb(TEXT_FAINT)).child(s)
        };
        card = card.child(meta);

        if let Some(msg) = local_error.clone().or(self.sync.error.clone()).or(notice.clone()) {
            let is_bad = local_error.is_some() || self.sync.error.is_some();
            card = card.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .bg(rgb(if is_bad { 0xfdecea } else { 0xeaf5ec }))
                    .text_color(rgb(if is_bad { DANGER } else { 0x2f6b3d }))
                    .text_size(px(12.5))
                    .child(msg),
            );
        }

        if self.sync.busy {
            let (msg, frac) = match &self.sync.progress {
                Some(p) => (
                    p.message.clone(),
                    if p.total > 0 {
                        (p.current as f32 / p.total as f32).clamp(0., 1.)
                    } else {
                        -1.0
                    },
                ),
                None => ("正在同步…".to_string(), -1.0),
            };
            card = card
                .child(div().text_size(px(12.5)).text_color(rgb(TEXT_SOFT)).child(msg))
                .when(frac >= 0.0, |d| {
                    d.child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded(px(3.))
                            .bg(rgb(0xe3e8f0))
                            .child(div().w(px((580. * frac).max(2.))).h(px(6.)).rounded(px(3.)).bg(rgb(ACCENT))),
                    )
                });
        }

        if let Some(res) = self.sync.result.clone().filter(|_| !self.sync.busy) {
            card = card.child(render_sync_result(&res));
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    ghost_btn("sync-test", if testing { "测试中…" } else { "测试连接" }).on_click({
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if can_test {
                                this.test_sync_form(window, cx);
                            }
                        })
                    }),
                )
                .child(ghost_btn("sync-save", "保存").on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.save_sync_form(cx);
                        cx.notify();
                    },
                )))
                .child(div().flex_1())
                .child(
                    ghost_btn("sync-preview", "预演（不写入）")
                        .when(self.sync.busy, |d| d.opacity(0.5))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.sync_form_and_run(true, window, cx);
                        })),
                )
                .child(
                    primary_btn("sync-run", if self.sync.busy { "同步中…" } else { "立即同步" })
                        .when(self.sync.busy, |d| d.opacity(0.5))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.sync_form_and_run(false, window, cx);
                        })),
                ),
        );

        card = card.child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(TEXT_FAINT))
                .child("密码以明文保存在本应用的 sync.json（仅当前用户目录可读）。首次建议先「预演」查看将上传/下载的数量，再执行同步。"),
        );

        let data_dir = joplin_core::paths::data_dir().display().to_string();
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .text_size(px(11.5))
                .text_color(rgb(TEXT_FAINT))
                .child("应用数据目录")
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .bg(rgb(0xf1f4fa))
                        .text_color(rgb(TEXT_SOFT))
                        .child(data_dir),
                )
                .child("配置、数据库、附件与日志均存放于此；可用 JOPLIN_RS_DATA_DIR 覆盖。"),
        );

        let _ = weak;
        modal_backdrop("sync-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = Modal::None;
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }
}

fn side_row(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w_full()
        .h(px(30.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(px(13.))
        .cursor_pointer()
        .text_color(rgb(if active { 0xffffff } else { SIDE_TEXT_SOFT }))
        .when(active, |d| d.bg(rgb(SIDE_ACTIVE)).font_weight(FontWeight::SEMIBOLD))
        .when(!active, |d| d.hover(|s| s.bg(rgb(SIDE_HOVER)).text_color(rgb(SIDE_TEXT))))
}

fn side_section_head(label: &'static str) -> Div {
    div()
        .flex_none()
        .pt(px(16.))
        .pb(px(5.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(11.))
        .line_height(px(14.))
        .text_color(rgb(SIDE_TEXT_FAINT))
        .child(label)
}

fn nav_icon(glyph: &'static str, size: f32) -> Div {
    div()
        .w(px(16.))
        .flex_none()
        .flex()
        .justify_center()
        .text_size(px(size))
        .line_height(px(16.))
        .text_color(rgb(SIDE_TEXT_FAINT))
        .child(glyph)
}

/// Inline SVG icons for the note meta line. Windows icon/emoji fonts do not
/// resolve through the GPUI text pipeline, so glyphs are drawn as tinted
/// alpha-mask SVGs instead.
const ICON_BOOK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3.6C6.6 2.6 4.8 2.3 2.4 2.5v10.2c2.4-.2 4.2.1 5.6 1.1 1.4-1 3.2-1.3 5.6-1.1V2.5C11.2 2.3 9.4 2.6 8 3.6z"/><path d="M8 3.6v10.2"/></svg>"##;
const ICON_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="M3.3 4.4h9.4M6.2 4.4V2.9h3.6v1.5M4.5 4.4l.5 8.7h6l.5-8.7M6.6 6.9v4M9.4 6.9v4"/></svg>"##;
const ICON_CHEVRON_DOWN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6.2 8 10.2l4-4"/></svg>"##;

fn meta_icon(data: &'static [u8], size: f32, color: u32) -> Svg {
    svg()
        .data(data)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// Sidebar row icon drawn with the same tinted SVG approach.
fn nav_emoji(data: &'static [u8]) -> Div {
    div()
        .w(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .data(data)
                .size(px(13.))
                .flex_none()
                .text_color(rgb(SIDE_TEXT_FAINT)),
        )
}

fn side_count(n: i64) -> Div {
    div()
        .ml_auto()
        .flex_none()
        .text_size(px(11.))
        .text_color(rgb(SIDE_TEXT_FAINT))
        .child(n.to_string())
}

fn render_sync_result(res: &joplin_core::sync::engine::SyncResult) -> AnyElement {
    let mut lines: Vec<AnyElement> = Vec::new();
    lines.push(
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .child(if res.dry_run { "预演结果" } else { "同步结果" })
            .into_any_element(),
    );
    lines.push(
        div()
            .child(format!(
                "下载 {} · 上传 {} · 跳过 {} · 本地删除 {} · 远端删除 {}",
                res.downloaded, res.uploaded, res.skipped, res.deleted_local, res.deleted_remote
            ))
            .into_any_element(),
    );
    lines.push(
        div()
            .child(format!(
                "远端条目 {} · 本地条目 {} · 附件 ↓{} ↑{}",
                res.remote_items, res.local_items, res.resources_down, res.resources_up
            ))
            .into_any_element(),
    );
    if res.deleted_local > 0 || res.deleted_remote > 0 {
        let mut parts: Vec<String> = Vec::new();
        if res.deleted_remote > 0 {
            parts.push(format!("本机删除、已同步到服务器 {} 项", res.deleted_remote));
        }
        if res.deleted_local > 0 {
            parts.push(format!("服务器端已删除、本地同步移除 {} 项", res.deleted_local));
        }
        lines.push(
            div()
                .child(format!(
                    "本次删除 {} 项：{}",
                    res.deleted_local + res.deleted_remote,
                    parts.join("；")
                ))
                .into_any_element(),
        );
    }
    if res.unsupported > 0 {
        lines.push(
            div()
                .child(format!(
                    "忽略 {} 个本应用不支持的远端条目（Joplin 修订历史等）。这些文件在服务器上保持原样，不会被下载、修改或删除。",
                    res.unsupported
                ))
                .into_any_element(),
        );
    }
    if res.conflicts > 0 {
        let mut text = format!(
            "⚠ {} 篇笔记在两端都被修改过：较新的一份保留原笔记，另一份已存为「…（冲突副本 时间）」并同步到服务器，两份内容都没有丢失。",
            res.conflicts
        );
        for n in res.conflict_notes.iter().take(5) {
            text.push_str("\n· ");
            text.push_str(n);
        }
        if res.conflict_notes.len() > 5 {
            text.push_str(&format!("\n… 另有 {} 条", res.conflict_notes.len() - 5));
        }
        lines.push(
            div()
                .px_2()
                .py_1()
                .rounded(px(5.))
                .bg(rgb(0xfff7e6))
                .text_color(rgb(0x8a5a12))
                .child(text)
                .into_any_element(),
        );
    }
    if !res.message.is_empty() {
        lines.push(div().child(res.message.clone()).into_any_element());
    }
    if !res.errors.is_empty() {
        let mut text = String::new();
        for e in res.errors.iter().take(5) {
            text.push_str("⚠ ");
            text.push_str(e);
            text.push('\n');
        }
        if res.errors.len() > 5 {
            text.push_str(&format!("… 另有 {} 条\n", res.errors.len() - 5));
        }
        lines.push(
            div()
                .px_2()
                .py_1()
                .rounded(px(5.))
                .bg(rgb(0xfdecea))
                .text_color(rgb(DANGER))
                .child(text)
                .into_any_element(),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded(px(7.))
        .bg(rgb(0xf5f7fb))
        .text_size(px(12.5))
        .text_color(rgb(TEXT_SOFT))
        .children(lines)
        .into_any_element()
}

/// App icon for the empty workspace page, decoded once from the bundled PNG.
fn home_app_icon() -> std::sync::Arc<Image> {
    const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
    static ICON: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, ICON_PNG.to_vec())))
        .clone()
}

/// App name and version shown on the empty workspace page.
fn home_app_label() -> String {
    format!("Joplin RS v{}", env!("CARGO_PKG_VERSION"))
}

/// Context-menu entry with the red "danger" tint for destructive actions.
fn markdown_editor_popup_item(label: &'static str, danger: bool) -> gpui_kit::component::menu::PopupMenuItem {
    let item = gpui_kit::component::menu::PopupMenuItem::new(label);
    if danger { item.danger() } else { item }
}

/// Right-click menu for the WYSIWYG editor: Cut / Copy / Paste / Select All,
/// wired to the editor's clipboard and selection actions. Cut and Copy are
/// disabled while there is no selection; Cut and Paste are disabled when the
/// document is read-only.
fn editor_context_menu(
    ed: Entity<markdown_editor::BlockEditorState>,
) -> impl Fn(
    gpui_kit::component::menu::PopupMenu,
    &mut Window,
    &mut Context<gpui_kit::component::menu::PopupMenu>,
) -> gpui_kit::component::menu::PopupMenu
+ 'static {
    move |menu, _, cx| {
        let (has_selection, readonly) =
            ed.read_with(cx, |state, _| (state.has_selection(), state.is_readonly()));
        menu.item(
            markdown_editor_popup_item("剪切", false)
                .disabled(readonly || !has_selection)
                .on_click(editor_menu_action(
                    ed.clone(),
                    markdown_editor::BlockEditorState::cut_selection,
                )),
        )
        .item(
            markdown_editor_popup_item("复制", false)
                .disabled(!has_selection)
                .on_click(editor_menu_action(
                    ed.clone(),
                    markdown_editor::BlockEditorState::copy_selection,
                )),
        )
        .item(
            markdown_editor_popup_item("粘贴", false)
                .disabled(readonly)
                .on_click(editor_menu_action(
                    ed.clone(),
                    markdown_editor::BlockEditorState::paste_from_clipboard,
                )),
        )
        .separator()
        .item(
            markdown_editor_popup_item("全选", false).on_click(editor_menu_action(
                ed.clone(),
                markdown_editor::BlockEditorState::select_all,
            )),
        )
    }
}

/// Click handler for a WYSIWYG context-menu entry: run the clipboard or
/// selection action on the editor, then hand focus back to it.
fn editor_menu_action(
    ed: Entity<markdown_editor::BlockEditorState>,
    run: fn(&mut markdown_editor::BlockEditorState, &mut Context<markdown_editor::BlockEditorState>),
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_: &ClickEvent, window, cx| {
        ed.update(cx, |state, cx| {
            run(state, cx);
            state.focus(window, cx);
        });
    }
}

#[cfg(test)]
mod editor_menu_tests {
    use super::editor_context_menu;
    use gpui_kit as gpui;
    use gpui_kit::component::menu::ContextMenuExt as _;
    use gpui_kit::{
        AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
        MouseButton, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext,
        Window, div, point, px,
    };
    use markdown_editor::{BlockEditor, BlockEditorState, BlockPosition, BlockSelection};

    struct MenuHarness(Entity<BlockEditorState>);

    impl Render for MenuHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .id("wysiwyg-editor")
                    .w(px(600.))
                    .h(px(300.))
                    .px(px(36.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .context_menu(editor_context_menu(self.0.clone()))
                    .child(BlockEditor::new(&self.0)),
            )
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
    }

    fn harness<'a>(
        cx: &'a mut TestAppContext,
        source: &str,
    ) -> (Entity<BlockEditorState>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            markdown_editor::init(cx);
        });
        let source = source.to_string();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            MenuHarness(cx.new(|cx| {
                BlockEditorState::new(window, cx).with_source(&source)
            }))
        });
        let editor = root.read_with(cx, |root, _| root.0.clone());
        cx.update(|window, cx| {
            editor.update(cx, |state, cx| state.focus(window, cx));
        });
        draw(cx);
        (editor, cx)
    }

    /// Right-click inside the WYSIWYG editor opens the clipboard menu, and
    /// choosing its first entry (剪切) cuts the selected text.
    #[gpui::test]
    fn right_click_in_wysiwyg_editor_opens_clipboard_menu(cx: &mut TestAppContext) {
        let (editor, cx) = harness(cx, "alpha beta gamma");
        editor.update(cx, |state, cx| {
            let id = state.model().document().leaves().next().unwrap().id();
            state
                .set_selection(
                    BlockSelection::Text {
                        anchor: BlockPosition::new(id, 6),
                        head: BlockPosition::new(id, 10),
                    },
                    cx,
                )
                .unwrap();
        });
        draw(cx);

        let press = point(px(100.), px(60.));
        cx.simulate_mouse_down(press, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(press, MouseButton::Right, Default::default());
        cx.run_until_parked();
        draw(cx);

        // The first menu entry sits inside the menu's content padding.
        let item = point(press.x + px(30.), press.y + px(17.));
        cx.simulate_mouse_move(item, None, Default::default());
        cx.simulate_click(item, Default::default());
        cx.run_until_parked();

        assert_eq!(
            editor.read_with(cx, |state, _| state.source()),
            "alpha  gamma"
        );
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("beta")
        );
        assert!(
            cx.update(|window, cx| {
                editor.read(cx).focus_handle(cx).is_focused(window)
            }),
            "focus returns to the editor"
        );
    }

    /// With only a caret, Cut is disabled, so choosing that entry changes
    /// neither the document nor the clipboard.
    #[gpui::test]
    fn right_click_with_caret_only_leaves_document_untouched(cx: &mut TestAppContext) {
        let (editor, cx) = harness(cx, "alpha beta gamma");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("sentinel".into()));

        let press = point(px(100.), px(60.));
        cx.simulate_mouse_down(press, MouseButton::Right, Default::default());
        cx.simulate_mouse_up(press, MouseButton::Right, Default::default());
        cx.run_until_parked();
        draw(cx);

        let item = point(press.x + px(30.), press.y + px(17.));
        cx.simulate_mouse_move(item, None, Default::default());
        cx.simulate_click(item, Default::default());
        cx.run_until_parked();

        assert_eq!(
            editor.read_with(cx, |state, _| state.source()),
            "alpha beta gamma"
        );
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("sentinel")
        );
    }
}

#[cfg(test)]
mod app_outline_tests {
    use crate::app::{AppView, Selection, ViewMode};
    use gpui_kit as gpui;
    use gpui_kit::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
            window.simulate_next_frame(cx);
        });
    }

    fn move_to(cx: &mut VisualTestContext, x: f32, y: f32) {
        cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::none());
        draw(cx);
    }

    fn click(cx: &mut VisualTestContext, x: f32, y: f32) {
        let p = point(px(x), px(y));
        cx.simulate_mouse_move(p, None, Modifiers::none());
        draw(cx);
        cx.simulate_mouse_down(p, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(p, MouseButton::Left, Modifiers::none());
        draw(cx);
        draw(cx);
    }

    /// The outline drawer hangs over the note body. Moving the pointer across
    /// the drawer — including its left edge that overhangs the editor's gutter
    /// (outside the editor's own bounds) — must not start hovering the blocks
    /// underneath and pop up the gutter handle.
    #[gpui::test]
    fn outline_panel_blocks_editor_hover(cx: &mut TestAppContext) {
        let dir =
            std::env::temp_dir().join(format!("joplin-rs-outline-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        unsafe {
            std::env::set_var(joplin_core::paths::DATA_DIR_ENV, &dir);
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            markdown_editor::init(cx);
        });
        let body = "# sublime text\n\nSoftware\n\n1. 安装插件，先安装 package control\n\nend"
            .to_string();
        let body_for_view = body.clone();
        let body_for_editor = body.clone();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut v = AppView::new(window, cx);
            let editor = crate::editor::create_wysiwyg_editor(&body_for_editor, window, cx);
            editor.update(cx, |state, _| {
                state.set_scroll_handle(v.editor_scroll.clone());
            });
            v.wysiwyg_editor = Some(editor);
            v.active = Some(joplin_core::model::Note {
                id: "n1".into(),
                title: "sublime text".into(),
                body: body_for_view,
                parent_id: String::new(),
                created_time: 0,
                updated_time: 0,
                is_todo: 0,
                todo_completed: 0,
                markup_language: 1,
                tags: vec!["Software".into()],
            });
            v.rendered = Some(joplin_core::model::RenderedNote {
                html: String::new(),
                word_count: 20,
                char_count: 100,
                outline: vec![
                    joplin_core::model::OutlineItem {
                        level: 1,
                        text: "sublime text".into(),
                        anchor: String::new(),
                    },
                    joplin_core::model::OutlineItem {
                        level: 2,
                        text: "(无标题)".into(),
                        anchor: String::new(),
                    },
                    joplin_core::model::OutlineItem {
                        level: 2,
                        text: "(无标题)".into(),
                        anchor: String::new(),
                    },
                ],
            });
            v.stats = Some(joplin_core::model::Stats {
                notes: 1,
                trash_notes: 0,
                folders: 0,
                resources: 0,
                tags: 0,
                data_dir: String::new(),
                work_db: String::new(),
                work_db_bytes: 0,
                synced_at: 0,
            });
            v.bootstrap = Some(joplin_core::commands::Bootstrap {
                ok: true,
                error: None,
                data_dir: String::new(),
                version: "test".into(),
                stats: None,
            });
            v.selection = Selection::All;
            v.view_mode = ViewMode::Wysiwyg;
            v
        });
        let editor = view.read_with(cx, |v, _| v.wysiwyg_editor.clone().unwrap());
        draw(cx);
        draw(cx);
        draw(cx);
        let hovered = |editor: &gpui::Entity<markdown_editor::BlockEditorState>,
                       cx: &VisualTestContext| editor.read_with(cx, |e, _| e.hovered_block());

        // Hovering the left gutter beside the first block shows its handle
        // while the drawer is closed.
        move_to(cx, 800., 120.);
        assert!(
            hovered(&editor, cx).is_some(),
            "the gutter beside a block still hovers that block"
        );
        // Moving onto the note title leaves the editor and clears the handle.
        move_to(cx, 700., 52.);
        assert!(
            hovered(&editor, cx).is_none(),
            "moving onto the title clears the editor hover"
        );

        // Clicking the title opens the outline drawer at the click position:
        // 700..880 in window space, covering the editor's left edge at 840.
        click(cx, 700., 52.);
        assert!(view.read_with(cx, |v, _| v.outline_open), "outline opens");
        for x in [720., 780., 820., 860.] {
            move_to(cx, x, 120.);
            assert!(
                hovered(&editor, cx).is_none(),
                "pointer at ({x}, 120) over the outline drawer must not hover the editor"
            );
        }

        // Closing the drawer restores gutter hover.
        click(cx, 700., 52.);
        assert!(
            !view.read_with(cx, |v, _| v.outline_open),
            "outline closes"
        );
        move_to(cx, 800., 120.);
        assert!(
            hovered(&editor, cx).is_some(),
            "closing the drawer restores the gutter hover"
        );
    }

    #[gpui::test]
    fn shell_columns_resize_by_dragging_dividers(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!(
            "joplin-rs-columns-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        unsafe {
            std::env::set_var(joplin_core::paths::DATA_DIR_ENV, &dir);
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            markdown_editor::init(cx);
        });
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut v = AppView::new(window, cx);
            v.stats = Some(joplin_core::model::Stats {
                notes: 1,
                trash_notes: 0,
                folders: 0,
                resources: 0,
                tags: 0,
                data_dir: String::new(),
                work_db: String::new(),
                work_db_bytes: 0,
                synced_at: 0,
            });
            v.bootstrap = Some(joplin_core::commands::Bootstrap {
                ok: true,
                error: None,
                data_dir: String::new(),
                version: "test".into(),
                stats: None,
            });
            v.selection = Selection::All;
            v.view_mode = ViewMode::Wysiwyg;
            v
        });
        draw(cx);
        draw(cx);
        draw(cx);

        let sidebar0 = cx.debug_bounds("shell-sidebar").expect("sidebar laid out");
        let list0 = cx.debug_bounds("shell-notelist").expect("note list laid out");
        assert!(
            (sidebar0.size.width - px(232.)).as_f32().abs() < 2.,
            "sidebar starts at 232, got {:?}",
            sidebar0.size.width
        );
        assert!(
            (list0.size.width - px(320.)).as_f32().abs() < 2.,
            "note list starts at 320, got {:?}",
            list0.size.width
        );

        // Drag the sidebar | note-list divider so the sidebar's right edge
        // lands at x = 300 (the sidebar starts at 232, so it gains 68px and
        // the note list gives them up).
        let y = sidebar0.origin.y + px(200.);
        let edge = sidebar0.right() - px(2.);
        cx.simulate_mouse_down(point(edge, y), MouseButton::Left, Modifiers::none());
        draw(cx);
        cx.simulate_mouse_move(point(px(300.), y), Some(MouseButton::Left), Modifiers::none());
        draw(cx);
        cx.simulate_mouse_up(point(px(300.), y), MouseButton::Left, Modifiers::none());
        draw(cx);
        draw(cx);

        let sidebar1 = cx.debug_bounds("shell-sidebar").expect("sidebar laid out");
        assert!(
            (sidebar1.size.width - px(300.)).as_f32().abs() < 2.,
            "sidebar follows the drag to 300, got {:?}",
            sidebar1.size.width
        );
        let list1 = cx.debug_bounds("shell-notelist").expect("note list laid out");
        assert!(
            (list1.size.width - px(252.)).as_f32().abs() < 2.,
            "note list gives up the sidebar's width and lands at 252, got {:?}",
            list1.size.width
        );

        // Drag the note-list | workspace divider so the note list narrows to
        // 240px; the sidebar has to keep its width.
        let edge2 = list1.right() - px(2.);
        let target = list1.left() + px(240.);
        cx.simulate_mouse_down(point(edge2, y), MouseButton::Left, Modifiers::none());
        draw(cx);
        cx.simulate_mouse_move(point(target, y), Some(MouseButton::Left), Modifiers::none());
        draw(cx);
        cx.simulate_mouse_up(point(target, y), MouseButton::Left, Modifiers::none());
        draw(cx);
        draw(cx);

        let list2 = cx.debug_bounds("shell-notelist").expect("note list laid out");
        assert!(
            (list2.size.width - px(240.)).as_f32().abs() < 2.,
            "note list follows the drag to 240, got {:?}",
            list2.size.width
        );
        let sidebar2 = cx.debug_bounds("shell-sidebar").expect("sidebar laid out");
        assert!(
            (sidebar2.size.width - px(300.)).as_f32().abs() < 2.,
            "resizing the note list leaves the sidebar alone, got {:?}",
            sidebar2.size.width
        );
        let _ = view;
    }
}
