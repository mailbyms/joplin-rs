//! PDF export built on Typst: Markdown -> Typst markup -> in-process compile -> PDF.

use crate::resources::{resource_id, ResourceImages};
use joplin_core::model::Note;
use joplin_core::state::AppState;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use typst::diag::FileError;
use typst::foundations::{Bytes, Datetime};
use typst::LibraryExt as _;
use typst_layout::PagedDocument;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, World};

// ------------------------------------------------------------------ world

struct PdfWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main: FileId,
    source: Source,
    files: HashMap<FileId, Bytes>,
}

impl World for PdfWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.main
    }
    fn source(&self, id: FileId) -> Result<Source, FileError> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(PathBuf::from(id.vpath().get_with_slash())))
        }
    }
    fn file(&self, id: FileId) -> Result<Bytes, FileError> {
        if id == self.main {
            return Ok(Bytes::from_string(self.source.text().to_string()));
        }
        self.files
            .get(&id)
            .cloned()
            .ok_or_else(|| FileError::NotFound(PathBuf::from(id.vpath().get_with_slash())))
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
    fn today(&self, _offset: Option<typst::foundations::Duration>) -> Option<Datetime> {
        None
    }
}

fn load_fonts() -> &'static (FontBook, Vec<Font>) {
    static CACHE: OnceLock<(FontBook, Vec<Font>)> = OnceLock::new();
    CACHE.get_or_init(|| {
        let windir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let dir = windir.join("Fonts");
        let candidates = [
            "msyh.ttc",
            "msyhbd.ttc",
            "msyhl.ttc",
            "simsun.ttc",
            "simhei.ttf",
            "simkai.ttf",
            "Deng.ttf",
            "Dengb.ttf",
            "consola.ttf",
            "consolab.ttf",
            "segoeui.ttf",
            "seguisym.ttf",
        ];
        let mut book = FontBook::new();
        let mut fonts = Vec::new();
        for name in candidates {
            let Ok(data) = std::fs::read(dir.join(name)) else {
                continue;
            };
            for font in Font::iter(Bytes::new(data)) {
                book.push(font.info().clone());
                fonts.push(font);
            }
        }
        (book, fonts)
    })
}

// ------------------------------------------------------------------ markdown AST

#[derive(Debug, Clone)]
enum Block {
    Heading(u8, Vec<Inline>),
    Paragraph(Vec<Inline>),
    CodeBlock { lang: String, code: String },
    List { ordered: bool, start: u64, items: Vec<Vec<Block>> },
    Quote(Vec<Block>),
    Table { aligns: Vec<Alignment>, head: Vec<Vec<Vec<Inline>>>, rows: Vec<Vec<Vec<Inline>>> },
    Rule,
}

#[derive(Debug, Clone)]
enum Inline {
    Text(String),
    Code(String),
    Soft,
    Hard,
    Strong(Vec<Inline>),
    Emph(Vec<Inline>),
    Strike(Vec<Inline>),
    Link { url: String, children: Vec<Inline> },
    Image { url: String, alt: String },
}

enum Container {
    Doc(Vec<Block>),
    Quote(Vec<Block>),
    Item(Vec<Block>),
    List { ordered: bool, start: u64, items: Vec<Vec<Block>> },
    Table {
        aligns: Vec<Alignment>,
        head: Vec<Vec<Vec<Inline>>>,
        rows: Vec<Vec<Vec<Inline>>>,
        in_head: bool,
        cur_row: Vec<Vec<Inline>>,
        cur_cell: Vec<Inline>,
    },
}

enum InlineWrap {
    Strong(usize),
    Emph(usize),
    Strike(usize),
    Link(String, usize),
    Image(String, usize),
}

fn parse_blocks(md: &str) -> Vec<Block> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    let mut st = ParseState {
        stack: vec![Container::Doc(Vec::new())],
        inlines: Vec::new(),
        wraps: Vec::new(),
        code: None,
        heading: None,
        table_head: false,
    };
    for event in Parser::new_ext(md, options) {
        st.feed(event);
    }
    st.finish()
}

struct ParseState {
    stack: Vec<Container>,
    inlines: Vec<Inline>,
    wraps: Vec<InlineWrap>,
    code: Option<(String, String)>,
    heading: Option<u8>,
    table_head: bool,
}

impl ParseState {
    fn push_block(&mut self, block: Block) {
        match self.stack.last_mut() {
            Some(Container::Doc(v)) | Some(Container::Quote(v)) | Some(Container::Item(v)) => v.push(block),
            Some(Container::List { items, .. }) => {
                if let Some(item) = items.last_mut() {
                    item.push(block);
                }
            }
            _ => {}
        }
    }

    fn flush_inlines_as_paragraph(&mut self) {
        if !self.inlines.is_empty() {
            let items = std::mem::take(&mut self.inlines);
            self.push_block(Block::Paragraph(items));
        }
    }

    fn wrap_start(&mut self, wrap: InlineWrap) {
        let start = self.inlines.len();
        let wrap = match wrap {
            InlineWrap::Strong(_) => InlineWrap::Strong(start),
            InlineWrap::Emph(_) => InlineWrap::Emph(start),
            InlineWrap::Strike(_) => InlineWrap::Strike(start),
            InlineWrap::Link(u, _) => InlineWrap::Link(u, start),
            InlineWrap::Image(u, _) => InlineWrap::Image(u, start),
        };
        self.wraps.push(wrap);
    }

    fn wrap_end(&mut self, kind: u8) {
        // kind: 0 strong, 1 emph, 2 strike, 3 link, 4 image
        let Some(wrap) = self.wraps.pop() else {
            return;
        };
        let (start, out) = match (kind, wrap) {
            (0, InlineWrap::Strong(s)) => (s, 0u8),
            (1, InlineWrap::Emph(s)) => (s, 1),
            (2, InlineWrap::Strike(s)) => (s, 2),
            (3, InlineWrap::Link(u, s)) => {
                let children: Vec<Inline> = self.inlines.drain(s..).collect();
                self.inlines.push(Inline::Link { url: u, children });
                return;
            }
            (4, InlineWrap::Image(u, s)) => {
                let children: Vec<Inline> = self.inlines.drain(s..).collect();
                let alt = plain_inline(&children);
                self.inlines.push(Inline::Image { url: u, alt });
                return;
            }
            _ => return,
        };
        let children: Vec<Inline> = self.inlines.drain(start..).collect();
        let item = match out {
            0 => Inline::Strong(children),
            1 => Inline::Emph(children),
            _ => Inline::Strike(children),
        };
        self.inlines.push(item);
    }

    fn feed(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some((_, code)) = self.code.as_mut() {
                    code.push_str(&text);
                } else {
                    self.inlines.push(Inline::Text(text.into_string()));
                }
            }
            Event::Code(text) => self.inlines.push(Inline::Code(text.into_string())),
            Event::InlineMath(text) => self.inlines.push(Inline::Text(format!("${text}$"))),
            Event::DisplayMath(text) => self.inlines.push(Inline::Text(format!("${text}$"))),
            Event::Html(html) | Event::InlineHtml(html) => {
                // Keep raw HTML visible but harmless.
                let cleaned = html.trim();
                if !cleaned.is_empty() && !cleaned.starts_with("<!--") {
                    self.inlines.push(Inline::Text(cleaned.to_string()));
                }
            }
            Event::SoftBreak => self.inlines.push(Inline::Soft),
            Event::HardBreak => self.inlines.push(Inline::Hard),
            Event::Rule => self.push_block(Block::Rule),
            Event::TaskListMarker(done) => self
                .inlines
                .push(Inline::Text(if done { "☑ ".into() } else { "☐ ".into() })),
            Event::FootnoteReference(name) => {
                self.inlines.push(Inline::Text(format!("[{name}]")))
            }
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {}
            Tag::Heading { level, .. } => {
                let n = match level {
                    pulldown_cmark::HeadingLevel::H1 => 1,
                    pulldown_cmark::HeadingLevel::H2 => 2,
                    pulldown_cmark::HeadingLevel::H3 => 3,
                    pulldown_cmark::HeadingLevel::H4 => 4,
                    pulldown_cmark::HeadingLevel::H5 => 5,
                    pulldown_cmark::HeadingLevel::H6 => 6,
                };
                self.heading = Some(n);
                self.inlines.clear();
            }
            Tag::BlockQuote(_) => {
                self.flush_inlines_as_paragraph();
                self.stack.push(Container::Quote(Vec::new()));
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(start) => {
                self.flush_inlines_as_paragraph();
                self.stack.push(Container::List {
                    ordered: start.is_some(),
                    start: start.unwrap_or(1),
                    items: Vec::new(),
                });
            }
            Tag::Item => {
                self.inlines.clear();
                self.stack.push(Container::Item(Vec::new()));
            }
            Tag::Table(aligns) => {
                self.flush_inlines_as_paragraph();
                self.stack.push(Container::Table {
                    aligns: aligns.into_iter().collect(),
                    head: Vec::new(),
                    rows: Vec::new(),
                    in_head: false,
                    cur_row: Vec::new(),
                    cur_cell: Vec::new(),
                });
            }
            Tag::TableHead => {
                self.inlines.clear();
                if let Some(Container::Table { in_head, .. }) = self.stack.last_mut() {
                    *in_head = true;
                }
            }
            Tag::TableRow => {
                self.inlines.clear();
            }
            Tag::TableCell => {
                self.inlines.clear();
            }
            Tag::Emphasis => self.wrap_start(InlineWrap::Emph(0)),
            Tag::Strong => self.wrap_start(InlineWrap::Strong(0)),
            Tag::Strikethrough => self.wrap_start(InlineWrap::Strike(0)),
            Tag::Link { dest_url, .. } => {
                self.wrap_start(InlineWrap::Link(dest_url.into_string(), 0));
            }
            Tag::Image { dest_url, .. } => {
                self.wrap_start(InlineWrap::Image(dest_url.into_string(), 0));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                if let Some((_, _)) = &self.code {
                    return;
                }
                if matches!(self.stack.last(), Some(Container::Table { .. })) {
                    return;
                }
                self.flush_inlines_as_paragraph();
            }
            TagEnd::Heading(_) => {
                let level = self.heading.take().unwrap_or(1);
                let items = std::mem::take(&mut self.inlines);
                self.push_block(Block::Heading(level, items));
            }
            TagEnd::BlockQuote(_) => {
                self.flush_inlines_as_paragraph();
                if let Some(Container::Quote(blocks)) = self.stack.pop() {
                    self.push_block(Block::Quote(blocks));
                }
            }
            TagEnd::CodeBlock => {
                if let Some((lang, code)) = self.code.take() {
                    let code = code.strip_suffix('\n').unwrap_or(&code).to_string();
                    self.push_block(Block::CodeBlock { lang, code });
                }
            }
            TagEnd::List(_) => {
                if let Some(Container::List { ordered, start, items }) = self.stack.pop() {
                    self.push_block(Block::List { ordered, start, items });
                }
            }
            TagEnd::Item => {
                self.flush_inlines_as_paragraph();
                if let Some(Container::Item(blocks)) = self.stack.pop() {
                    if let Some(Container::List { items, .. }) = self.stack.last_mut() {
                        items.push(blocks);
                    }
                }
            }
            TagEnd::Table => {
                if let Some(Container::Table { aligns, head, rows, .. }) = self.stack.pop() {
                    self.push_block(Block::Table { aligns, head, rows });
                }
            }
            TagEnd::TableHead => {
                if let Some(Container::Table { head, cur_row, in_head, .. }) = self.stack.last_mut() {
                    if !cur_row.is_empty() {
                        let row = std::mem::take(cur_row);
                        head.push(row);
                    }
                    *in_head = false;
                }
            }
            TagEnd::TableRow => {
                if let Some(Container::Table { cur_row, .. }) = self.stack.last_mut() {
                    let row = std::mem::take(cur_row);
                    if let Some(Container::Table { head, rows, in_head, .. }) = self.stack.last_mut()
                    {
                        if *in_head {
                            head.push(row);
                        } else {
                            rows.push(row);
                        }
                    }
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.inlines);
                if let Some(Container::Table { cur_row, .. }) = self.stack.last_mut() {
                    cur_row.push(cell);
                }
            }
            TagEnd::Emphasis => self.wrap_end(1),
            TagEnd::Strong => self.wrap_end(0),
            TagEnd::Strikethrough => self.wrap_end(2),
            TagEnd::Link => self.wrap_end(3),
            TagEnd::Image => self.wrap_end(4),
            _ => {}
        }
    }

    fn finish(self) -> Vec<Block> {
        match self.stack.into_iter().next() {
            Some(Container::Doc(v)) => v,
            _ => Vec::new(),
        }
    }
}

fn plain_inline(items: &[Inline]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            Inline::Text(t) | Inline::Code(t) => out.push_str(t),
            Inline::Soft | Inline::Hard => out.push(' '),
            Inline::Strong(c) | Inline::Emph(c) | Inline::Strike(c) => out.push_str(&plain_inline(c)),
            Inline::Link { children, .. } => out.push_str(&plain_inline(children)),
            Inline::Image { alt, .. } => out.push_str(alt),
        }
    }
    out
}

// ------------------------------------------------------------------ typst emitter

const TYPST_SPECIALS: &str = "\\#$*_`<>@[]~^";

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        if TYPST_SPECIALS.contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn typst_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct EmitCtx<'a> {
    images: &'a ResourceImages,
    files: HashMap<FileId, Bytes>,
    missing: Vec<String>,
}

fn ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        _ => "png",
    }
}

impl EmitCtx<'_> {
    fn inline(&mut self, items: &[Inline]) -> String {
        let mut out = String::new();
        for item in items {
            match item {
                Inline::Text(t) => out.push_str(&esc(t)),
                Inline::Code(t) => {
                    out.push_str("#raw(");
                    out.push_str(&typst_str(t));
                    out.push(')');
                }
                Inline::Soft => out.push(' '),
                Inline::Hard => out.push_str("#linebreak()"),
                Inline::Strong(c) => {
                    out.push_str("#strong[");
                    out.push_str(&self.inline(c));
                    out.push(']');
                }
                Inline::Emph(c) => {
                    out.push_str("#emph[");
                    out.push_str(&self.inline(c));
                    out.push(']');
                }
                Inline::Strike(c) => {
                    out.push_str("#strike[");
                    out.push_str(&self.inline(c));
                    out.push(']');
                }
                Inline::Link { url, children } => {
                    let text = self.inline(children);
                    if text == esc(url) {
                        out.push_str(&format!("#link({})", typst_str(url)));
                    } else if text.is_empty() {
                        out.push_str(&format!("#link({})", typst_str(url)));
                    } else {
                        out.push_str(&format!("#link({})[{}]", typst_str(url), text));
                    }
                }
                Inline::Image { url, alt } => {
                    if let Some(id) = resource_id(url) {
                        if let Some((mime, bytes)) = self.images.bytes(&id) {
                            let ext = ext_for_mime(&mime);
                            let path = format!("img/{id}.{ext}");
                            let file_id = FileId::new(RootedPath::new(VirtualRoot::Project, VirtualPath::new(path.clone()).expect("valid image path")));
                            self.files.entry(file_id).or_insert_with(|| Bytes::new(bytes));
                            out.push_str(&format!("#image(\"{path}\", width: 85%)"));
                            continue;
                        }
                    }
                    if url.starts_with("http://") || url.starts_with("https://") {
                        let label = if alt.is_empty() { url.as_str() } else { alt.as_str() };
                        out.push_str(&format!("#link({})[{}]", typst_str(url), esc(label)));
                    } else if !alt.is_empty() {
                        self.missing.push(alt.clone());
                        out.push_str(&format!("#text(fill: luma(120))[{}]", esc(&format!("[图片：{alt}]"))));
                    }
                }
            }
        }
        out
    }

    fn blocks(&mut self, blocks: &[Block], out: &mut String, indent: usize, tight: bool) {
        let pad = " ".repeat(indent);
        for block in blocks {
            match block {
                Block::Heading(level, items) => {
                    let text = self.inline(items);
                    if text.trim().is_empty() {
                        continue;
                    }
                    let eq = "=".repeat((*level).clamp(1, 6) as usize);
                    out.push_str(&format!("{pad}{eq} {text}\n\n"));
                }
                Block::Paragraph(items) => {
                    let text = self.inline(items);
                    if text.trim().is_empty() {
                        continue;
                    }
                    if !tight {
                        out.push_str(&pad);
                    }
                    out.push_str(&text);
                    out.push_str(if tight { "\n" } else { "\n\n" });
                }
                Block::CodeBlock { lang, code } => {
                    out.push_str(&pad);
                    out.push_str("#raw(block: true");
                    if !lang.is_empty() {
                        out.push_str(&format!(", lang: {}", typst_str(lang)));
                    }
                    out.push_str(", ");
                    out.push_str(&typst_str(code));
                    out.push_str(")\n\n");
                }
                Block::Quote(children) => {
                    out.push_str(&pad);
                    out.push_str("#quote(block: true, attribution: none)[\n");
                    self.blocks(children, out, indent + 2, false);
                    out.push_str(&format!("{pad}]\n\n"));
                }
                Block::List { ordered, start, items } => {
                    let tight_list = items.iter().all(|item| {
                        item.iter().all(|b| matches!(b, Block::Paragraph(_) | Block::List { .. }))
                    }) && items.iter().all(|item| item.len() <= 2);
                    for (idx, item) in items.iter().enumerate() {
                        let marker = if *ordered {
                            format!("{}. ", start + idx as u64)
                        } else {
                            "- ".to_string()
                        };
                        let mut first = true;
                        for child in item {
                            match child {
                                Block::Paragraph(inlines) => {
                                    let text = self.inline(inlines);
                                    if first {
                                        out.push_str(&format!("{pad}{marker}{text}\n"));
                                        first = false;
                                    } else {
                                        out.push_str(&format!("{pad}{}  {text}\n", " ".repeat(marker.len())));
                                    }
                                }
                                Block::List { .. } => {
                                    if first {
                                        out.push_str(&format!("{pad}{marker}\n"));
                                        first = false;
                                    }
                                    self.blocks(std::slice::from_ref(child), out, indent + marker.len().max(2), tight_list);
                                }
                                other => {
                                    self.blocks(std::slice::from_ref(other), out, indent + 2, false);
                                }
                            }
                        }
                        if first {
                            out.push_str(&format!("{pad}{marker}\n"));
                        }
                    }
                    if !tight {
                        out.push('\n');
                    }
                }
                Block::Table { aligns, head, rows } => {
                    let cols = aligns.len().max(
                        head.iter().chain(rows.iter()).map(|r| r.len()).max().unwrap_or(0),
                    );
                    if cols == 0 {
                        continue;
                    }
                    let align_items: Vec<&str> = (0..cols)
                        .map(|i| match aligns.get(i).copied().unwrap_or(Alignment::None) {
                            Alignment::Left => "left",
                            Alignment::Center => "center",
                            Alignment::Right => "right",
                            Alignment::None => "left",
                        })
                        .collect();
                    out.push_str(&format!(
                        "{pad}#table(\n{pad}  columns: {cols},\n{pad}  align: ({}),\n{pad}  inset: 5pt,\n{pad}  stroke: 0.5pt + luma(190),\n",
                        align_items.join(", ")
                    ));
                    if !head.is_empty() {
                        out.push_str(&format!("{pad}  table.header("));
                        let cells: Vec<String> = head
                            .iter()
                            .flat_map(|row| row.iter())
                            .map(|cell| format!("[{}]", self.inline(cell)))
                            .collect();
                        out.push_str(&cells.join(", "));
                        out.push_str("),\n");
                    }
                    for row in rows {
                        let cells: Vec<String> = row
                            .iter()
                            .map(|cell| format!("[{}]", self.inline(cell)))
                            .collect();
                        out.push_str(&format!("{pad}  {},\n", cells.join(", ")));
                    }
                    out.push_str(&format!("{pad})\n\n"));
                }
                Block::Rule => {
                    out.push_str(&format!("{pad}#line(length: 100%, stroke: 0.5pt + luma(180))\n\n"));
                }
            }
        }
    }
}

fn build_typst(
    note: &Note,
    folder: &str,
    images: &ResourceImages,
) -> (String, HashMap<FileId, Bytes>, Vec<String>) {
    let mut blocks = parse_blocks(&note.body);
    let title = if note.title.trim().is_empty() { "无标题笔记" } else { note.title.trim() };

    // Drop a leading H1 that merely repeats the note title.
    if let Some(Block::Heading(1, inlines)) = blocks.first() {
        if plain_inline(inlines).trim() == title {
            blocks.remove(0);
        }
    }

    let mut ctx = EmitCtx {
        images,
        files: HashMap::new(),
        missing: Vec::new(),
    };
    let mut body = String::new();
    ctx.blocks(&blocks, &mut body, 0, false);

    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let mut header_parts: Vec<String> = Vec::new();
    if !folder.is_empty() {
        header_parts.push(folder.to_string());
    }
    header_parts.push(stamp);
    let header_text = esc(&format!("{title} · {}", header_parts.join(" · ")));

    let tags = if note.tags.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = note.tags.iter().map(|t| esc(&format!("#{t}"))).collect();
        format!("#text(size: 9pt, fill: luma(110))[{}]\n\n", list.join("  "))
    };

    let src = format!(
        r##"#set document(title: {title_str})
#set page(
  paper: "a4",
  margin: (top: 24mm, bottom: 20mm, left: 18mm, right: 18mm),
  header: align(right)[#text(size: 8pt, fill: luma(130))[{header_text}]],
  header-ascent: 40%,
  footer: context align(center)[#text(size: 8pt, fill: luma(130))[#counter(page).display("1 / 1", both: true)]],
)
#set text(font: ("Microsoft YaHei", "SimSun", "Segoe UI", "SimHei"), size: 10.5pt, lang: "zh", region: "cn")
#set par(leading: 0.85em, justify: true, spacing: 1.15em)
#show heading: set block(above: 1.3em, below: 0.65em)
#show heading.where(level: 1): set text(size: 18pt, weight: "bold")
#show heading.where(level: 2): set text(size: 15pt, weight: "bold")
#show heading.where(level: 3): set text(size: 13pt, weight: "bold")
#show heading.where(level: 4): set text(size: 11.5pt, weight: "bold")
#show heading.where(level: 5): set text(size: 10.5pt, weight: "bold")
#show heading.where(level: 6): set text(size: 10.5pt, weight: "bold", style: "italic")
#show raw: set text(font: ("Consolas", "Microsoft YaHei"), size: 9.5pt)
#show raw.where(block: true): it => block(
  width: 100%,
  fill: luma(245),
  inset: (x: 8pt, y: 7pt),
  radius: 3pt,
  stroke: 0.4pt + luma(228),
  it,
)
#show link: set text(fill: rgb("#1d4ed8"))
#show image: set align(center)
#set block(spacing: 0.9em)

#text(size: 22pt, weight: "bold")[{title_text}]

{tags}{body}
"##,
        title_str = typst_str(title),
        title_text = esc(title),
    );

    (src, ctx.files, ctx.missing)
}

// ------------------------------------------------------------------ public API

pub fn export_note(
    _state: &AppState,
    images: &ResourceImages,
    note: &Note,
    folder: &str,
    path: &Path,
) -> Result<(), String> {
    let (source, files, _missing) = build_typst(note, folder, images);
    let (book, fonts) = load_fonts();
    if fonts.is_empty() {
        return Err("未找到可用的系统字体（Microsoft YaHei / SimSun），无法生成 PDF".into());
    }
    let main = FileId::new(RootedPath::new(VirtualRoot::Project, VirtualPath::new("main.typ").expect("valid main path")));
    let source = Source::new(main, source);
    let world = PdfWorld {
        library: LazyHash::new(Library::default()),
        book: LazyHash::new(book.clone()),
        fonts: fonts.clone(),
        main,
        source,
        files,
    };
    let result = typst::compile::<PagedDocument>(&world);
    let document = match result.output {
        Ok(doc) => doc,
        Err(errors) => {
            let text: Vec<String> = errors.iter().take(4).map(|e| format!("{} [{:?}]", e.message, e.span)).collect();
            return Err(format!("Typst 排版失败：{}", text.join("；")));
        }
    };
    let pdf = typst_pdf::pdf(&document, &typst_pdf::PdfOptions::default()).map_err(|errs| {
        let text: Vec<String> = errs.iter().take(4).map(|e| e.message.to_string()).collect();
        format!("PDF 生成失败：{}", text.join("；"))
    })?;
    std::fs::write(path, pdf).map_err(|e| format!("无法写入 {}：{e}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use joplin_core::state::AppState;
    use std::sync::Arc;

    #[test]
    fn exports_rich_markdown_to_pdf() {
        let dir = std::env::temp_dir().join(format!("joplin-gpui-pdf-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        unsafe {
            std::env::set_var(joplin_core::paths::DATA_DIR_ENV, &dir);
        }
        let state = Arc::new(AppState::init().expect("state"));
        let images = ResourceImages::new(state.clone());
        let body = r#"# 测试笔记

这是正文，含 **加粗**、*斜体*、~~删除线~~、`inline code` 与 [链接](https://example.com)。

## 列表

- 第一项
- 第二项
  - 嵌套项

1. 有序一
2. 有序二

## 代码

```rust
fn main() {
    println!("hello <world> # not markup $x$");
}
```

> 引用段落
> 第二行

| 名称 | 数值 |
| :--- | ---: |
| 甲 | 1 |
| 乙 | 2 |

---

![不存在的图](:/00000000000000000000000000000000)
"#;
        let note = Note {
            id: "0".repeat(32),
            title: "测试笔记".into(),
            body: body.into(),
            parent_id: "1".repeat(32),
            created_time: 0,
            updated_time: 0,
            is_todo: 0,
            todo_completed: 0,
            markup_language: 1,
            tags: vec!["标签".into()],
        };
        let out = dir.join("out.pdf");
        export_note(&state, &images, &note, "笔记本", &out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"%PDF"), "not a PDF: {:?}", &bytes[..bytes.len().min(20)]);
        assert!(bytes.len() > 3000, "suspiciously small PDF: {}", bytes.len());
        println!("pdf bytes: {}", bytes.len());
    }
}
