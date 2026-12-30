//! Application state and event logic (everything that is not rendering).

use crate::editor;
use crate::pdf;
use crate::resources::{normalize_inline_images, ResourceImages};
use crate::roundtrip;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::input::EditorState;
use gpui_kit::*;
use joplin_core::commands as core;
use joplin_core::model::{Folder, Note, NoteSummary, RenderedNote, Stats, Tag};
use joplin_core::state::AppState;
use joplin_core::sync;
use joplin_core::sync::engine::{SyncProgress, SyncResult};
use markdown_editor::{BlockEditorEvent, BlockEditorState, BlockId, PasteRequest};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Wysiwyg,
    Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveStatus {
    Saved,
    Dirty,
    Saving,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    All,
    Folder(String),
    Tag(String),
    Trash,
    Search(String),
}

#[derive(Clone)]
pub enum Modal {
    None,
    Sync,
    About,
    NewFolder { parent_id: String },
    ConfirmDelete(NoteSummary),
    ConfirmPurgeNote(NoteSummary),
    ConfirmEmptyTrash(usize),
    /// Ctrl+K in the typewriter view: edit or remove the link at the caret.
    LinkPrompt { input: Entity<InputState> },
    /// The caption (alt text) of an image block was clicked.
    ImageCaptionPrompt { block: BlockId, input: Entity<InputState> },
}

#[derive(Default)]
pub struct SyncUi {
    pub status: Option<sync::SyncStatus>,
    pub busy: bool,
    pub progress: Option<SyncProgress>,
    pub result: Option<SyncResult>,
    pub error: Option<String>,
    pub feed: Vec<String>,
    pub last_phase: String,
}

pub struct SyncForm {
    pub url: Entity<InputState>,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    pub interval: Entity<InputState>,
    pub auto_sync: bool,
    pub allow_invalid_certs: bool,
    pub testing: bool,
    pub notice: Option<String>,
    pub local_error: Option<String>,
}

pub struct AppView {
    pub state: Arc<AppState>,
    pub images: ResourceImages,
    pub bootstrap: Option<core::Bootstrap>,
    pub folders: Vec<Folder>,
    pub tags: Vec<Tag>,
    pub stats: Option<Stats>,
    pub notes: Vec<NoteSummary>,
    pub selection: Selection,
    pub active: Option<Note>,
    /// True only for live notes (not recycle-bin previews): guards every write.
    pub active_editable: bool,
    pub rendered: Option<RenderedNote>,
    pub view_mode: ViewMode,
    pub status: SaveStatus,
    pub dirty: bool,
    pub search_input: Entity<InputState>,
    pub title_input: Entity<InputState>,
    pub folder_input: Entity<InputState>,
    pub source_editor: Option<Entity<EditorState>>,
    pub wysiwyg_editor: Option<Entity<BlockEditorState>>,
    pub editor_sub: Option<Subscription>,
    /// Banner above the typewriter view: round-trip protection notice or a
    /// cosmetic-normalisation hint.
    pub roundtrip_notice: Option<String>,
    /// True when the banner is a read-only lock (raw HTML, front matter, ...).
    pub roundtrip_readonly: bool,
    pub editor_scroll: ScrollHandle,
    pub outline_open: bool,
    /// Pointer currently rests on the floating outline toggle.
    pub outline_toggle_hovered: bool,
    /// Pointer currently rests inside the expanded outline panel.
    pub outline_panel_hovered: bool,
    /// Pending delayed collapse of the outline panel; replaced/dropped to
    /// cancel it.
    pub outline_close_task: Option<Task<()>>,
    pub expanded: HashSet<String>,
    pub sync: SyncUi,
    pub modal: Modal,
    pub sync_form: Option<SyncForm>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub save_task: Option<Task<()>>,
    pub render_task: Option<Task<()>>,
    pub search_task: Option<Task<()>>,
    pub notice_task: Option<Task<()>>,
    pub sync_tasks: Vec<Task<()>>,
    pub auto_sync_task: Option<Task<()>>,
    pub pdf_busy: bool,
    pub menu_bar: Entity<gpui_kit::component::menu::AppMenuBar>,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        joplin_core::startup_log(&format!(
            "app data dir: {} ({} override={})",
            joplin_core::paths::data_dir().display(),
            joplin_core::paths::DATA_DIR_ENV,
            std::env::var_os(joplin_core::paths::DATA_DIR_ENV).is_some()
        ));
        let state = match AppState::init() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[joplin-rs] profile 初始化失败: {e}");
                AppState::fallback(&e)
            }
        };
        let state = Arc::new(state);
        let images = ResourceImages::new(state.clone());
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索  Ctrl+F"));
        let title_input = cx.new(|cx| InputState::new(window, cx).placeholder("无标题笔记"));
        let folder_input = cx.new(|cx| InputState::new(window, cx).placeholder("笔记本名称"));

        cx.subscribe_in(
            &search_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_search_change(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &title_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_title_change(window, cx);
                }
            },
        )
        .detach();
        // Closing the window with the title-bar button flushes the pending save.
        {
            let weak = cx.entity().downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let _ = weak.update(cx, |this, cx| this.flush_save(window, cx));
                true
            });
        }

        Self {
            state,
            images,
            bootstrap: None,
            folders: Vec::new(),
            tags: Vec::new(),
            stats: None,
            notes: Vec::new(),
            selection: Selection::All,
            active: None,
            active_editable: false,
            rendered: None,
            view_mode: ViewMode::Wysiwyg,
            status: SaveStatus::Saved,
            dirty: false,
            search_input,
            title_input,
            folder_input,
            source_editor: None,
            wysiwyg_editor: None,
            editor_sub: None,
            roundtrip_notice: None,
            roundtrip_readonly: false,
            editor_scroll: ScrollHandle::new(),
            outline_open: false,
            outline_toggle_hovered: false,
            outline_panel_hovered: false,
            outline_close_task: None,
            expanded: HashSet::new(),
            sync: SyncUi::default(),
            modal: Modal::None,
            sync_form: None,
            notice: None,
            error: None,
            save_task: None,
            render_task: None,
            search_task: None,
            notice_task: None,
            sync_tasks: Vec::new(),
            auto_sync_task: None,
            pdf_busy: false,
            menu_bar: gpui_kit::component::menu::AppMenuBar::new(cx),
        }
    }

    /// Load the shell, then kick off the one-shot startup sync when configured.
    pub fn boot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = core::bootstrap(&self.state);
        if result.ok {
            self.load_shell();
            self.refresh_notes();
        }
        self.bootstrap = Some(result);
        self.reload_sync_status(cx);
        if self.sync.status.as_ref().is_some_and(|s| s.configured) && !self.sync.busy {
            self.run_sync(false, window, cx);
        }
        self.arm_auto_sync(window, cx);
        cx.notify();
    }

    pub fn load_shell(&mut self) {
        match core::list_folders(&self.state) {
            Ok(v) => self.folders = v,
            Err(e) => self.error = Some(e.to_string()),
        }
        match core::list_tags(&self.state) {
            Ok(v) => self.tags = v,
            Err(e) => self.error = Some(e.to_string()),
        }
        match core::get_stats(&self.state) {
            Ok(v) => self.stats = Some(v),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn search_hit_to_summary(hit: joplin_core::model::SearchHit) -> NoteSummary {
        NoteSummary {
            id: hit.id,
            title: hit.title,
            parent_id: hit.parent_id,
            created_time: 0,
            updated_time: hit.updated_time,
            deleted_time: 0,
            is_todo: 0,
            todo_completed: 0,
            excerpt: hit.excerpt,
        }
    }

    pub fn refresh_notes(&mut self) {
        match &self.selection {
            Selection::Search(query) => {
                let q = query.clone();
                match core::search_notes(&self.state, q, None) {
                    Ok(hits) => {
                        self.notes = hits.into_iter().map(Self::search_hit_to_summary).collect()
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            Selection::Trash => match core::list_trash_notes(&self.state) {
                Ok(v) => self.notes = v,
                Err(e) => self.error = Some(e.to_string()),
            },
            Selection::Folder(id) => {
                match core::list_notes(&self.state, Some(id.clone()), None, None, None) {
                    Ok(v) => self.notes = v,
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            Selection::Tag(id) => {
                match core::list_notes(&self.state, None, Some(id.clone()), None, None) {
                    Ok(v) => self.notes = v,
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            Selection::All => {
                match core::list_notes(&self.state, None, None, None, None) {
                    Ok(v) => self.notes = v,
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        }
    }

    fn reload_sync_status(&mut self, _cx: &mut Context<Self>) {
        match sync::sync_status() {
            Ok(s) => self.sync.status = Some(s),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn show_notice(&mut self, msg: impl Into<String>, window: &Window, cx: &mut Context<Self>) {
        self.notice = Some(msg.into());
        self.notice_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(4000)).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
    }

    pub fn clear_error(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
    }

    // ---------------------------------------------------------------- notes

    pub fn clear_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_task = None;
        self.editor_sub = None;
        self.source_editor = None;
        self.wysiwyg_editor = None;
        self.roundtrip_notice = None;
        self.roundtrip_readonly = false;
        self.dirty = false;
        self.active = None;
        self.active_editable = false;
        self.rendered = None;
        self.status = SaveStatus::Saved;
        self.title_input
            .update(cx, |s, cx| s.set_value("", window, cx));
    }

    fn rebuild_rendered(&mut self) {
        if let Some(note) = &self.active {
            match core::render_markdown(&self.state, note.body.clone()) {
                Ok(r) => self.rendered = Some(r),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }

    fn build_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_sub = None;
        self.source_editor = None;
        self.wysiwyg_editor = None;
        self.roundtrip_notice = None;
        self.roundtrip_readonly = false;
        if !self.active_editable {
            return;
        }
        let Some(note) = self.active.clone() else {
            return;
        };
        match self.view_mode {
            ViewMode::Source => {
                let ed = editor::create_source_editor(&note.body, window, cx);
                let sub = cx.subscribe_in(
                    &ed,
                    window,
                    |this, _, ev: &InputEvent, window, cx| {
                        if matches!(ev, InputEvent::Change) {
                            this.on_source_changed(window, cx);
                        }
                    },
                );
                self.editor_sub = Some(sub);
                self.source_editor = Some(ed);
            }
            ViewMode::Wysiwyg => {
                let ed = editor::create_wysiwyg_editor(&note.body, window, cx);
                ed.update(cx, |state, cx| {
                    state.set_scroll_handle(self.editor_scroll.clone());
                    // Block-selection border and drop indicator match the
                    // blue border of a selected note card in the list.
                    state.set_editor_style(
                        markdown_editor::BlockEditorStyle::default()
                            .with_accent(Hsla::from(rgb(crate::theme::NOTE_CARD_BORDER))),
                        cx,
                    );
                });
                // Round-trip guard: never let the typewriter view save back a
                // document it cannot faithfully reproduce.
                let round = ed.read(cx).source();
                if let Some(issue) = roundtrip::unsafe_round_trip(&note.body, &round) {
                    ed.update(cx, |state, cx| state.set_readonly(true, cx));
                    self.roundtrip_notice = Some(roundtrip::readonly_notice(&issue));
                    self.roundtrip_readonly = true;
                } else {
                    let stored = roundtrip::canonical_editor_markdown(&note.body).replace("\r\n", "\n");
                    let rendered = roundtrip::canonical_editor_markdown(&round).replace("\r\n", "\n");
                    if stored.trim() != rendered.trim() {
                        self.roundtrip_notice = Some(
                            "该视图会规范化 Markdown 排版（列表符号、空行等），内容不会丢失。".into(),
                        );
                    }
                }
                let sub = cx.subscribe_in(
                    &ed,
                    window,
                    |this, _, ev: &BlockEditorEvent, window, cx| match ev {
                        BlockEditorEvent::Changed { .. } => this.on_wysiwyg_changed(window, cx),
                        BlockEditorEvent::LinkClicked { url } => {
                            this.on_link_click(url.to_string(), window, cx)
                        }
                        BlockEditorEvent::EditLinkRequested { url } => {
                            this.open_link_prompt(url.as_ref().map(|u| u.to_string()), window, cx)
                        }
                        BlockEditorEvent::InsertImageRequested => {
                            this.on_insert_image_requested(window, cx)
                        }
                        BlockEditorEvent::ImageCaptionRequested { block, alt } => {
                            this.open_caption_prompt(*block, alt.clone(), window, cx)
                        }
                        BlockEditorEvent::ImageReplaceRequested { block } => {
                            this.on_replace_image(*block, window, cx)
                        }
                        BlockEditorEvent::PasteRequested { request, item } => {
                            this.on_host_paste(request, item, window, cx)
                        }
                        _ => {}
                    },
                );
                self.editor_sub = Some(sub);
                self.wysiwyg_editor = Some(ed);
            }
        }
    }

    /// Give keyboard focus back to the current editor after a host dialog.
    pub fn refocus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ed) = self.wysiwyg_editor.clone() {
            ed.update(cx, |state, cx| state.focus(window, cx));
        } else if let Some(ed) = self.source_editor.clone() {
            ed.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    // ------------------------------------------------- link / image prompts

    pub fn open_link_prompt(
        &mut self,
        current: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://… 或 :/笔记ID（留空移除链接）")
                .default_value(current.unwrap_or_default())
        });
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm_link_prompt(window, cx);
            }
        })
        .detach();
        self.modal = Modal::LinkPrompt { input: input.clone() };
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn confirm_link_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Modal::LinkPrompt { input } = &self.modal else {
            return;
        };
        let url = input.read(cx).value().trim().to_string();
        self.modal = Modal::None;
        if let Some(ed) = self.wysiwyg_editor.clone() {
            ed.update(cx, |state, cx| {
                state.set_link(if url.is_empty() { None } else { Some(url.as_str()) }, cx);
            });
        }
        self.refocus_editor(window, cx);
        cx.notify();
    }

    pub fn open_caption_prompt(
        &mut self,
        block: BlockId,
        alt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("图片说明（留空清除）")
                .default_value(alt)
        });
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm_caption_prompt(window, cx);
            }
        })
        .detach();
        self.modal = Modal::ImageCaptionPrompt {
            block,
            input: input.clone(),
        };
        window.focus(&input.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn confirm_caption_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Modal::ImageCaptionPrompt { block, input } = &self.modal else {
            return;
        };
        let block = *block;
        let alt = input.read(cx).value().trim().to_string();
        self.modal = Modal::None;
        if let Some(ed) = self.wysiwyg_editor.clone() {
            ed.update(cx, |state, cx| {
                state.set_image_alt(block, &alt, cx);
            });
        }
        self.refocus_editor(window, cx);
        cx.notify();
    }

    /// Dismiss a prompt modal and put focus back in the editor.
    pub fn cancel_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Modal::None;
        self.refocus_editor(window, cx);
        cx.notify();
    }

    // ---------------------------------------------------- images & paste

    fn pick_image_file(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title("选择图片")
            .add_filter("图片", &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "ico"])
            .pick_file()
    }

    /// Store an image file as a Joplin resource and return its 32-hex id.
    fn store_image_file(&mut self, path: &Path) -> Result<String, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("读取图片失败：{e}"))?;
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.png");
        let mime = mime_from_name(filename);
        core::create_resource(&self.state, &bytes, mime, filename)
            .map(|r| r.id)
            .map_err(|e| e.to_string())
    }

    fn on_insert_image_requested(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.pick_image_file() else {
            self.refocus_editor(window, cx);
            return;
        };
        match self.store_image_file(&path) {
            Ok(id) => {
                let md = format!("![](:/{id})");
                if let Some(ed) = self.wysiwyg_editor.clone() {
                    ed.update(cx, |state, cx| {
                        state.insert_markdown(&md, cx);
                    });
                }
                self.refocus_editor(window, cx);
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn on_replace_image(&mut self, block: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.pick_image_file() else {
            self.refocus_editor(window, cx);
            return;
        };
        match self.store_image_file(&path) {
            Ok(id) => {
                let url = format!(":/{id}");
                if let Some(ed) = self.wysiwyg_editor.clone() {
                    ed.update(cx, |state, cx| {
                        state.set_image_url(block, &url, cx);
                    });
                }
                self.refocus_editor(window, cx);
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// Resolve an intercepted paste: images (raw bitmaps or image files) are
    /// stored as resources and inserted as `![](:/id)`; text passes through.
    fn on_host_paste(
        &mut self,
        request: &PasteRequest,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut chunks: Vec<String> = Vec::new();
        let mut text_only = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let mime = image.format.mime_type();
                    let filename = format!("paste.{}", image.format.extension());
                    match core::create_resource(&self.state, &image.bytes, mime, &filename) {
                        Ok(res) => chunks.push(format!("![](:/{})", res.id)),
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
                ClipboardEntry::String(s) => {
                    if !s.text.is_empty() {
                        text_only.push(s.text.clone());
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    for path in paths.paths() {
                        if is_image_path(path) {
                            let path = path.clone();
                            match self.store_image_file(&path) {
                                Ok(id) => chunks.push(format!("![](:/{id})")),
                                Err(e) => self.error = Some(e),
                            }
                        } else {
                            text_only.push(path.display().to_string());
                        }
                    }
                }
            }
        }
        let image_count = chunks.len();
        for text in text_only {
            chunks.push(text);
        }
        let combined = if chunks.is_empty() {
            if let Some(text) = item.text() {
                (!text.is_empty()).then_some(text)
            } else {
                None
            }
        } else {
            Some(chunks.join("\n"))
        };
        if let Some(ed) = self.wysiwyg_editor.clone() {
            let text = combined.as_deref();
            ed.update(cx, |state, cx| {
                state.apply_paste(request, text, cx);
            });
        }
        if image_count > 0 {
            self.refocus_editor(window, cx);
        }
        cx.notify();
    }

    pub fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection == Selection::Trash {
            return;
        }
        self.flush_save(window, cx);
        match core::get_note(&self.state, id.to_string()) {
            Ok(note) => {
                self.active_editable = true;
                let title = note.title.clone();
                self.active = Some(note);
                self.dirty = false;
                self.status = SaveStatus::Saved;
                self.error = None;
                self.title_input
                    .update(cx, |s, cx| s.set_value(title, window, cx));
                self.rebuild_rendered();
                self.build_editor(window, cx);
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn open_trash_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(window, cx);
        self.editor_sub = None;
        self.source_editor = None;
        self.wysiwyg_editor = None;
        match core::get_trash_note(&self.state, id.to_string()) {
            Ok(detail) => {
                let title = detail.note.title.clone();
                self.active = Some(detail.note);
                self.active_editable = false;
                self.rendered = Some(detail.rendered);
                self.dirty = false;
                self.status = SaveStatus::Saved;
                self.error = None;
                self.title_input
                    .update(cx, |s, cx| s.set_value(title, window, cx));
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn select(&mut self, next: Selection, window: &mut Window, cx: &mut Context<Self>) {
        if next == self.selection {
            return;
        }
        let was_trash = self.selection == Selection::Trash;
        let is_trash = next == Selection::Trash;
        if was_trash != is_trash {
            self.flush_save(window, cx);
            self.clear_editor(window, cx);
        }
        let is_search = matches!(next, Selection::Search(_));
        self.selection = next;
        if !is_search {
            self.search_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.refresh_notes();
        cx.notify();
    }

    pub fn set_view_mode(&mut self, mode: ViewMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.view_mode == mode || self.active.is_none() || !self.active_editable {
            return;
        }
        self.flush_save(window, cx);
        self.view_mode = mode;
        self.build_editor(window, cx);
        cx.notify();
    }

    pub fn toggle_view_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.view_mode {
            ViewMode::Source => ViewMode::Wysiwyg,
            ViewMode::Wysiwyg => ViewMode::Source,
        };
        self.set_view_mode(next, window, cx);
    }

    pub fn on_title_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active_editable {
            return;
        }
        let title = self.title_input.read(cx).value().to_string();
        let Some(note) = self.active.as_mut() else {
            return;
        };
        if note.title == title {
            return;
        }
        note.title = title;
        self.mark_dirty(window, cx);
    }

    fn on_source_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.source_editor.clone() else {
            return;
        };
        let body = ed.read(cx).value().to_string();
        self.on_body_changed(body, window, cx);
    }

    fn on_wysiwyg_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.wysiwyg_editor.clone() else {
            return;
        };
        let body = ed.read(cx).source();
        self.on_body_changed(body, window, cx);
    }

    fn on_body_changed(&mut self, body: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.active_editable {
            return;
        }
        let Some(note) = self.active.as_mut() else {
            return;
        };
        if note.body == body {
            return;
        }
        note.body = body;
        self.mark_dirty(window, cx);
    }

    fn mark_dirty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dirty = true;
        self.status = SaveStatus::Dirty;
        self.save_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(900)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.flush_save(window, cx);
            });
        }));
        self.render_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(160)).await;
            let _ = this.update_in(cx, |this, _window, cx| {
                this.rebuild_rendered();
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Write the pending draft immediately (synchronous; SQLite is local).
    pub fn flush_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.save_task = None;
        if !self.dirty || !self.active_editable {
            return;
        }
        let Some(note) = self.active.clone() else {
            return;
        };
        let body = normalize_inline_images(&self.state, &note.body);
        match core::save_note(&self.state, note.id.clone(), note.title.clone(), body.clone()) {
            Ok(summary) => {
                if let Some(current) = self.active.as_mut() {
                    if current.id == note.id {
                        if current.body == note.body {
                            current.body = body;
                        }
                        current.updated_time = summary.updated_time;
                    }
                }
                self.dirty = false;
                self.status = SaveStatus::Saved;
                self.refresh_notes();
                cx.notify();
            }
            Err(e) => {
                self.dirty = true;
                self.status = SaveStatus::Dirty;
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bootstrap.as_ref().is_some_and(|b| b.ok) {
            return;
        }
        self.flush_save(window, cx);
        let mut folder_id = match &self.selection {
            Selection::Folder(id) => id.clone(),
            _ => String::new(),
        };
        if folder_id.is_empty() {
            folder_id = self.folders.first().map(|f| f.id.clone()).unwrap_or_default();
        }
        if folder_id.is_empty() {
            self.error = Some("请先创建一个笔记本".into());
            cx.notify();
            return;
        }
        match core::create_note(&self.state, folder_id, "无标题笔记".into()) {
            Ok(note) => {
                if matches!(self.selection, Selection::Trash | Selection::Search(_)) {
                    self.selection = Selection::All;
                    self.search_input
                        .update(cx, |s, cx| s.set_value("", window, cx));
                }
                self.load_shell();
                self.refresh_notes();
                self.open_note(&note.id, window, cx);
                window.focus(&self.title_input.focus_handle(cx), cx);
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn delete_note(&mut self, target: NoteSummary, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.notes.clone();
        let at = before.iter().position(|n| n.id == target.id);
        let was_active = self.active.as_ref().is_some_and(|n| n.id == target.id) && self.active_editable;
        if was_active {
            self.save_task = None;
            self.dirty = false;
        }
        match core::delete_note(&self.state, target.id.clone()) {
            Ok(()) => {
                if was_active {
                    self.clear_editor(window, cx);
                }
                self.load_shell();
                if let Selection::Search(q) = self.selection.clone() {
                    match core::search_notes(&self.state, q, None) {
                        Ok(hits) => {
                            self.notes = hits.into_iter().map(Self::search_hit_to_summary).collect()
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                } else {
                    self.refresh_notes();
                }
                if was_active {
                    let neighbour = at
                        .and_then(|i| before.get(i + 1).or_else(|| i.checked_sub(1).and_then(|p| before.get(p))))
                        .filter(|n| n.id != target.id)
                        .cloned();
                    if let Some(n) = neighbour {
                        self.open_note(&n.id, window, cx);
                    }
                }
                self.show_notice("已成功将笔记移动到回收站", window, cx);
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn restore_note(&mut self, target: NoteSummary, window: &mut Window, cx: &mut Context<Self>) {
        match core::restore_note(&self.state, target.id.clone()) {
            Ok(_) => {
                if self.active.as_ref().is_some_and(|n| n.id == target.id) && !self.active_editable {
                    self.clear_editor(window, cx);
                }
                self.load_shell();
                if let Selection::Search(q) = self.selection.clone() {
                    match core::search_notes(&self.state, q, None) {
                        Ok(hits) => {
                            self.notes = hits.into_iter().map(Self::search_hit_to_summary).collect()
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                } else {
                    self.refresh_notes();
                }
                self.show_notice(
                    format!("已恢复笔记「{}」", if target.title.is_empty() { "无标题笔记" } else { &target.title }),
                    window,
                    cx,
                );
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn purge_note(&mut self, target: NoteSummary, window: &mut Window, cx: &mut Context<Self>) {
        match core::permanently_delete_note(&self.state, target.id.clone()) {
            Ok(()) => {
                if self.selection == Selection::Trash
                    && self.active.as_ref().is_some_and(|n| n.id == target.id)
                {
                    self.clear_editor(window, cx);
                }
                self.load_shell();
                self.refresh_notes();
                self.show_notice(
                    format!("已永久删除「{}」", if target.title.is_empty() { "无标题笔记" } else { &target.title }),
                    window,
                    cx,
                );
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match core::empty_trash(&self.state) {
            Ok(count) => {
                if self.selection == Selection::Trash {
                    self.clear_editor(window, cx);
                }
                self.load_shell();
                self.refresh_notes();
                self.show_notice(format!("回收站已清空（{count} 篇笔记）"), window, cx);
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn create_folder(&mut self, parent_id: String, _window: &mut Window, cx: &mut Context<Self>) {
        let title = self.folder_input.read(cx).value().trim().to_string();
        if title.is_empty() {
            return;
        }
        match core::create_folder(&self.state, title, parent_id) {
            Ok(_) => {
                self.modal = Modal::None;
                self.load_shell();
                self.refresh_notes();
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    pub fn move_note(&mut self, note_id: &str, folder_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match core::move_note(&self.state, note_id.to_string(), folder_id.to_string()) {
            Ok(moved) => {
                if let Some(active) = self.active.as_mut() {
                    if active.id == note_id {
                        active.parent_id = moved.parent_id;
                        active.updated_time = moved.updated_time;
                    }
                }
                self.load_shell();
                self.refresh_notes();
                self.show_notice("已移动笔记", window, cx);
                cx.notify();
            }
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    // ---------------------------------------------------------- search

    fn on_search_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().to_string();
        self.search_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.apply_search(&query, window, cx);
            });
        }));
    }

    fn apply_search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bootstrap.as_ref().is_some_and(|b| b.ok) {
            return;
        }
        let q = query.trim().to_string();
        if q.is_empty() {
            if matches!(self.selection, Selection::Search(_)) {
                self.selection = Selection::All;
            }
            self.refresh_notes();
            cx.notify();
            return;
        }
        // Search leaves the bin: a deleted note must not stay open in an
        // editable-looking view.
        if self.selection == Selection::Trash {
            self.flush_save(window, cx);
            self.clear_editor(window, cx);
        }
        match core::search_notes(&self.state, q.clone(), None) {
            Ok(hits) => {
                self.notes = hits.into_iter().map(Self::search_hit_to_summary).collect();
                self.selection = Selection::Search(q);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    // ---------------------------------------------------------- outline

    /// Expand the outline drawer (hovering the toggle or the drawer itself).
    pub fn open_outline(&mut self, cx: &mut Context<Self>) {
        self.outline_close_task = None;
        if !self.outline_open {
            self.outline_open = true;
            cx.notify();
        }
    }

    pub fn set_outline_toggle_hovered(
        &mut self,
        hovered: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.outline_toggle_hovered = hovered;
        if hovered {
            self.outline_panel_hovered = false;
            self.open_outline(cx);
        } else {
            self.close_outline_soon(160, window, cx);
        }
    }

    pub fn set_outline_panel_hovered(
        &mut self,
        hovered: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.outline_panel_hovered = hovered;
        if hovered {
            // The expanded drawer covers the toggle, so the pointer can only
            // be over one of the two at a time.
            self.outline_toggle_hovered = false;
            self.open_outline(cx);
        } else {
            self.close_outline_soon(80, window, cx);
        }
    }

    /// Collapse after a short grace period so the pointer can travel between
    /// the toggle and its drawer (matching the original WebView behaviour).
    fn close_outline_soon(&mut self, delay_ms: u64, window: &Window, cx: &mut Context<Self>) {
        self.outline_close_task = None;
        if !self.outline_open {
            return;
        }
        self.outline_close_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.outline_close_task = None;
                if this.outline_open
                    && !this.outline_toggle_hovered
                    && !this.outline_panel_hovered
                {
                    this.outline_open = false;
                    cx.notify();
                }
            });
        }));
    }

    pub fn jump_to_outline(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection == Selection::Trash {
            return;
        }
        match self.view_mode {
            ViewMode::Source => {
                let Some(ed) = self.source_editor.clone() else {
                    return;
                };
                let source = self.active.as_ref().map(|n| n.body.clone()).unwrap_or_default();
                ed.update(cx, |state, cx| {
                    editor::jump_to_heading_source(state, &source, index, cx);
                    state.focus(window, cx);
                });
            }
            ViewMode::Wysiwyg => {
                let Some(ed) = self.wysiwyg_editor.clone() else {
                    return;
                };
                ed.update(cx, |state, cx| {
                    editor::jump_to_heading_wysiwyg(state, index, cx);
                    state.focus(window, cx);
                });
            }
        }
        cx.notify();
    }

    pub fn on_link_click(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = url.strip_prefix(":/") {
            let id = id.split(['#', '?', '/']).next().unwrap_or("").to_string();
            if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                // Internal note link: open when the target is a note.
                if core::get_note(&self.state, id.clone()).is_ok() {
                    self.open_note(&id, window, cx);
                }
            }
        } else if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
            open_external(&url);
        }
    }

    pub fn open_in_trash_preview(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = target.strip_prefix(":/") {
            let id = id.split(['#', '?', '/']).next().unwrap_or("").to_string();
            if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                if core::get_note(&self.state, id.clone()).is_ok() {
                    // Leave the bin to open the live note.
                    self.selection = Selection::All;
                    self.refresh_notes();
                    self.clear_editor(window, cx);
                    self.open_note(&id, window, cx);
                }
            }
        } else if target.starts_with("http://") || target.starts_with("https://") {
            open_external(&target);
        }
    }

    // ---------------------------------------------------------- sync

    pub fn run_sync(&mut self, dry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync.busy {
            return;
        }
        self.sync.busy = true;
        self.sync.result = None;
        self.sync.error = None;
        self.sync.progress = None;
        self.sync.feed.clear();
        self.sync.last_phase.clear();
        cx.notify();

        let state = self.state.clone();
        let (tx, rx) = async_channel::unbounded::<SyncProgress>();

        // Progress pump: drains engine callbacks on the main thread.
        let progress_task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(p) = rx.recv().await {
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.on_sync_progress(p);
                    cx.notify();
                });
            }
        });

        let tx_for_engine = tx.clone();
        let done_task = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let progress = move |p: SyncProgress| {
                        let _ = tx_for_engine.try_send(p);
                    };
                    if dry {
                        sync::sync_preview(&state, &progress)
                    } else {
                        sync::sync_run(&state, &progress)
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.on_sync_done(dry, result, window, cx);
            });
        });
        self.sync_tasks = vec![progress_task, done_task];
    }

    fn on_sync_progress(&mut self, p: SyncProgress) {
        let line = ticker_line(&p);
        self.sync.progress = Some(p.clone());
        if let Some(line) = line {
            let same_phase = self.sync.last_phase == p.phase;
            self.sync.last_phase = p.phase.clone();
            if same_phase {
                self.sync.feed.pop();
            }
            self.sync.feed.push(line);
            while self.sync.feed.len() > 3 {
                self.sync.feed.remove(0);
            }
        }
    }

    fn on_sync_done(
        &mut self,
        dry: bool,
        result: Result<SyncResult, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync.busy = false;
        self.sync_tasks.clear();
        match result {
            Ok(res) => {
                self.sync.feed.push(ticker_summary(&res));
                while self.sync.feed.len() > 3 {
                    self.sync.feed.remove(0);
                }
                self.sync.result = Some(res);
                if !dry {
                    self.load_shell();
                    self.refresh_notes();
                    self.reload_sync_status(cx);
                    // Reload the open note so remote changes show up, unless
                    // the user has unsaved edits in it.
                    if self.active_editable && !self.dirty {
                        if let Some(id) = self.active.as_ref().map(|n| n.id.clone()) {
                            if core::get_note(&self.state, id.clone()).is_ok() {
                                self.open_note(&id, window, cx);
                            } else {
                                self.clear_editor(window, cx);
                            }
                        }
                    }
                    self.arm_auto_sync(window, cx);
                }
            }
            Err(e) => {
                self.sync.error = Some(e);
                self.sync.feed.push("同步失败".into());
                while self.sync.feed.len() > 3 {
                    self.sync.feed.remove(0);
                }
            }
        }
        cx.notify();
    }

    pub fn sync_from_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync.busy {
            return;
        }
        if !self.sync.status.as_ref().is_some_and(|s| s.configured) {
            self.open_sync_dialog(window, cx);
            return;
        }
        self.flush_save(window, cx);
        self.run_sync(false, window, cx);
    }

    pub fn sync_now(&mut self, dry: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(window, cx);
        self.run_sync(dry, window, cx);
    }

    fn arm_auto_sync(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.auto_sync_task = None;
        let Some(status) = self.sync.status.as_ref() else {
            return;
        };
        if !status.auto_sync || !status.configured {
            return;
        }
        let minutes = status.interval_minutes.max(1) as u64;
        self.auto_sync_task = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(minutes * 60))
                .await;
            let alive = this
                .update_in(cx, |this, window, cx| {
                    if !this.sync.busy {
                        this.flush_save(window, cx);
                        this.run_sync(false, window, cx);
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        }));
    }

    // ---------------------------------------------------------- sync dialog

    pub fn open_sync_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_form.is_some() {
            self.modal = Modal::Sync;
            cx.notify();
            return;
        }
        let cfg = sync::load_config().unwrap_or_default();
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/remote.php/dav/files/user/Joplin/").default_value(cfg.url.clone()));
        let username = cx.new(|cx| InputState::new(window, cx).default_value(cfg.username.clone()));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("WebDAV 密码")
                .default_value(cfg.password.clone())
        });
        let interval = cx.new(|cx| InputState::new(window, cx).default_value(cfg.interval_minutes.max(1).to_string()));
        self.sync_form = Some(SyncForm {
            url,
            username,
            password,
            interval,
            auto_sync: cfg.auto_sync,
            allow_invalid_certs: cfg.allow_invalid_certs,
            testing: false,
            notice: None,
            local_error: None,
        });
        self.modal = Modal::Sync;
        cx.notify();
    }

    fn form_config(&self, cx: &App) -> Option<sync::SyncConfig> {
        let form = self.sync_form.as_ref()?;
        let mut cfg = sync::load_config().unwrap_or_default();
        cfg.url = form.url.read(cx).value().to_string();
        cfg.username = form.username.read(cx).value().to_string();
        cfg.password = form.password.read(cx).value().to_string();
        cfg.auto_sync = form.auto_sync;
        cfg.allow_invalid_certs = form.allow_invalid_certs;
        cfg.interval_minutes = form
            .interval
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(1)
            .clamp(1, 720);
        Some(cfg)
    }

    pub fn save_sync_form(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(cfg) = self.form_config(cx) else {
            return false;
        };
        match sync::sync_set_config(cfg) {
            Ok(status) => {
                if let Some(form) = self.sync_form.as_mut() {
                    form.notice = Some("配置已保存".into());
                    form.local_error = None;
                }
                self.sync.status = Some(status);
                true
            }
            Err(e) => {
                if let Some(form) = self.sync_form.as_mut() {
                    form.local_error = Some(e.to_string());
                }
                false
            }
        }
    }

    pub fn test_sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cfg) = self.form_config(cx) else {
            return;
        };
        if let Some(form) = self.sync_form.as_mut() {
            if form.testing {
                return;
            }
            form.testing = true;
            form.notice = None;
            form.local_error = None;
        }
        cx.notify();
        let task = cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { sync::sync_test(cfg) })
                .await;
            let _ = this.update_in(cx, |this, _window, cx| {
                if let Some(form) = this.sync_form.as_mut() {
                    form.testing = false;
                    match res {
                        Ok(msg) => form.notice = Some(msg),
                        Err(e) => form.local_error = Some(e),
                    }
                }
                cx.notify();
            });
        });
        self.sync_tasks.push(task);
    }

    pub fn sync_form_and_run(&mut self, dry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync.busy || !self.save_sync_form(cx) {
            cx.notify();
            return;
        }
        self.flush_save(window, cx);
        self.run_sync(dry, window, cx);
    }

    // ---------------------------------------------------------- pdf

    pub fn export_pdf_for(&mut self, target: NoteSummary, window: &mut Window, cx: &mut Context<Self>) {
        if self.pdf_busy {
            return;
        }
        self.flush_save(window, cx);
        let note = match core::get_note(&self.state, target.id.clone()) {
            Ok(n) => n,
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        let name = sanitize_filename(if note.title.is_empty() { "无标题笔记" } else { &note.title });
        let Some(path) = rfd::FileDialog::new()
            .set_title("导出为 PDF")
            .add_filter("PDF 文档", &["pdf"])
            .set_file_name(format!("{name}.pdf"))
            .save_file()
        else {
            return;
        };
        self.pdf_busy = true;
        cx.notify();
        let folder = self
            .folders
            .iter()
            .find(|f| f.id == note.parent_id)
            .map(|f| f.title.clone())
            .unwrap_or_default();
        let state = self.state.clone();
        let images = self.images.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let target = path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { pdf::export_note(&state, &images, &note, &folder, &target) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pdf_busy = false;
                match res {
                    Ok(()) => this.show_notice(format!("已导出 PDF：{}", path.display()), window, cx),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        });
        self.sync_tasks.push(task);
    }

    pub fn menu_view_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection != Selection::Trash {
            self.set_view_mode(ViewMode::Source, window, cx);
        }
    }

    pub fn menu_view_wysiwyg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection != Selection::Trash {
            self.set_view_mode(ViewMode::Wysiwyg, window, cx);
        }
    }

    pub fn menu_sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync.status.as_ref().is_some_and(|s| s.configured) {
            self.flush_save(window, cx);
            self.run_sync(false, window, cx);
        } else {
            self.open_sync_dialog(window, cx);
        }
    }

    pub fn menu_sync_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync.status.as_ref().is_some_and(|s| s.configured) {
            self.flush_save(window, cx);
            self.run_sync(true, window, cx);
        } else {
            self.open_sync_dialog(window, cx);
        }
    }

    pub fn menu_sync_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sync_dialog(window, cx);
    }

    pub fn menu_about(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Modal::About;
        cx.notify();
    }

    pub fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_save(window, cx);
        cx.quit();
    }
}

fn ticker_line(p: &SyncProgress) -> Option<String> {
    match p.phase.as_str() {
        "apply" | "connect" => None,
        "done" => Some(if p.message.starts_with("预演") { "预演已完成".into() } else { "已完成".into() }),
        _ => {
            let text = p.message.trim();
            (!text.is_empty()).then(|| text.to_string())
        }
    }
}

fn ticker_summary(result: &SyncResult) -> String {
    let mut parts = vec![format!("下载 {}", result.downloaded), format!("上传 {}", result.uploaded)];
    let deleted = result.deleted_local + result.deleted_remote;
    if deleted > 0 {
        parts.push(format!("删除 {deleted}"));
    }
    if result.resources_down + result.resources_up > 0 {
        parts.push(format!("附件 ↓{} ↑{}", result.resources_down, result.resources_up));
    }
    if result.conflicts > 0 {
        parts.push(format!("冲突 {}", result.conflicts));
    }
    format!("同步完成：{}", parts.join(" · "))
}

fn is_image_path(path: &Path) -> bool {
    !mime_from_name(&path.file_name().and_then(|n| n.to_str()).unwrap_or("")).is_empty()
}

/// MIME type for a file name extension; empty when unknown (the core then
/// sniffs the bytes).
fn mime_from_name(name: &str) -> &'static str {
    match name.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("tif") | Some("tiff") => "image/tiff",
        _ => "",
    }
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().to_string();
    if trimmed.is_empty() { "无标题笔记".into() } else { trimmed }
}

pub fn open_external(url: &str) {
    let _ = open::that(url);
}
