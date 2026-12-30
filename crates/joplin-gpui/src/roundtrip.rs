//! Round-trip guard for the WYSIWYG (typewriter) editor.
//!
//! Parsing a note into the block editor and serialising it back rewrites
//! formatting. Cosmetic rewriting is fine, but silently dropping content is
//! not: the result would be saved to SQLite and then propagated to every other
//! device over WebDAV. Refuse to edit (read-only + banner) whenever the
//! round-trip would lose anything.
//!
//! Ported from the former React `WysiwygEditor.tsx` (`unsafeRoundTrip`,
//! `readonlyNotice`, `canonicalEditorMarkdown`).

use regex::Regex;
use std::sync::LazyLock;

/// What the typewriter view was asked to keep but would not survive a
/// round-trip. A 1-based source line when the culprit is locatable, 0
/// otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoundTripIssue {
    /// What cannot be preserved, e.g. "原始 HTML".
    pub reason: &'static str,
    /// 1-based source line when the culprit is locatable, 0 otherwise.
    pub line: usize,
}

static FRONT_MATTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^---\r?\n.*?\r?\n---(?:\r?\n|$)").unwrap());
static FENCE_BACKTICK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)```.*?```").unwrap());
static FENCE_TILDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)~~~.*?~~~").unwrap());
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`[^`\n]*`").unwrap());
static BR_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?\s*>").unwrap());
static BR_TAG_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[ \t]*<br\s*/?>[ \t]*$").unwrap());
static FENCE_MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(`{3,}|~{3,})").unwrap());
static JOPLIN_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":/[0-9a-fA-F]{32}").unwrap());
static IMAGE_RATIO_ALT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"!\[\d+(?:\.\d+)?\]\((:\/[0-9a-fA-F]{32})\)").unwrap()
});
static URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s<>)\]"']+"#).unwrap());

/// How much real content a Markdown string carries: alphanumeric (including
/// CJK) characters outside URLs, ignoring backslash escapes, whitespace and
/// punctuation. The typewriter view legitimately re-formats table padding,
/// delimiters and `[url](url)` autolinks, which shrinks the raw length by more
/// than half on table-heavy notes without dropping anything; this metric stays
/// unchanged for those rewrites and drops only when text is really lost.
fn content_len(s: &str) -> usize {
    let unescaped = s.replace('\\', " ");
    let cleaned = URL_RE.replace_all(&unescaped, " ");
    cleaned.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Blanks fenced blocks and inline code **in place** — every character becomes
/// a space but line breaks stay — so a match offset in the result still maps
/// back to the line the user sees in 源码 mode.
fn mask_code(src: &str) -> String {
    let blank = |caps: &regex::Captures<'_>| -> String {
        caps.get(0)
            .map(|m| {
                m.as_str()
                    .chars()
                    .map(|c| if c == '\n' { '\n' } else { ' ' })
                    .collect()
            })
            .unwrap_or_default()
    };
    let fenced = FENCE_BACKTICK.replace_all(src, blank);
    let tilded = FENCE_TILDE.replace_all(&fenced, blank);
    INLINE_CODE.replace_all(&tilded, blank).into_owned()
}

/// Length of an HTML opener starting at `rest`, or `None`. Mirrors
/// `(?<!\\)(?:<!--|<![A-Za-z]|<\/?[A-Za-z][A-Za-z0-9-]*(?=[\s/>]))`:
/// `<https://…>` and `<user@host>` are Markdown autolinks, not HTML.
fn html_opener_len(rest: &[u8]) -> Option<usize> {
    if rest.starts_with(b"!--") {
        return Some(4);
    }
    if rest.len() >= 2 && rest[0] == b'!' && rest[1].is_ascii_alphabetic() {
        return Some(2);
    }
    let mut i = 0;
    if rest.first() == Some(&b'/') {
        i = 1;
    }
    if rest.get(i).is_some_and(|b| b.is_ascii_alphabetic()) {
        i += 1;
        while rest
            .get(i)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            i += 1;
        }
        let next = rest.get(i).copied();
        if next.is_some_and(|b| b.is_ascii_whitespace() || b == b'/' || b == b'>') {
            return Some(i);
        }
    }
    None
}

/// Byte index of the first raw-HTML opener that is not escaped by `\`.
fn find_html_tag(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' && (i == 0 || bytes[i - 1] != b'\\') && html_opener_len(&bytes[i + 1..]).is_some() {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// 1-based line number of byte `index` inside `text`.
fn line_of(text: &str, index: usize) -> usize {
    text[..index.min(text.len())].bytes().filter(|b| *b == b'\n').count() + 1
}

fn joplin_ids(src: &str) -> String {
    let mut ids: Vec<&str> = JOPLIN_ID.find_iter(src).map(|m| m.as_str()).collect();
    ids.sort_unstable();
    ids.join(",")
}

/// Does the note survive parsing into the typewriter view and serialising back?
/// `src` is the stored Markdown, `round` what the editor would save back.
pub fn unsafe_round_trip(src: &str, round: &str) -> Option<RoundTripIssue> {
    if FRONT_MATTER.is_match(src) {
        return Some(RoundTripIssue {
            reason: "YAML front matter",
            line: 1,
        });
    }
    let masked = mask_code(src);
    // `<br>` in any spelling is the editor's empty-line placeholder or a
    // hand-written break kept as-is; neither is markup the round-trip would
    // swallow. Blank it with equal-length spaces so line numbers survive.
    let prose = BR_TAG
        .replace_all(&masked, |caps: &regex::Captures<'_>| {
            " ".repeat(caps.get(0).map(|m| m.len()).unwrap_or(0))
        })
        .into_owned();
    if let Some(index) = find_html_tag(&prose) {
        return Some(RoundTripIssue {
            reason: "原始 HTML",
            line: line_of(&prose, index),
        });
    }
    if joplin_ids(src) != joplin_ids(round) {
        return Some(RoundTripIssue {
            reason: "Joplin 附件或内部笔记链接",
            line: 0,
        });
    }
    // Re-formatting usually makes the content grow or stay the same size.
    // Only a substantial shrink means nodes were actually dropped; compare
    // real content (see `content_len`) so table padding and autolink
    // shortening do not count as loss.
    let src_len = content_len(src) as isize;
    let round_len = content_len(round) as isize;
    let threshold = 200isize.max((src_len as f64 * 0.25) as isize);
    if src_len - round_len > threshold {
        return Some(RoundTripIssue {
            reason: "部分内容",
            line: 0,
        });
    }
    None
}

/// The banner text shown above a protected note.
pub fn readonly_notice(issue: &RoundTripIssue) -> String {
    if issue.line > 0 {
        format!(
            "此笔记第 {} 行含{}，已设为只读以保护原文。请用「源码」模式编辑。",
            issue.line, issue.reason
        )
    } else {
        format!(
            "此笔记含{}，打字机视图无法无损还原，已设为只读以保护原文。请用「源码」模式编辑。",
            issue.reason
        )
    }
}

/// Normalise the cosmetic differences this editor introduces so the
/// "formatting will be normalised" notice only fires for real rewrites.
///
/// An image's alt text holding a ratio (`![1.00](:/id)`) is an editor
/// implementation detail; strip it. A whole line that is only `<br>` is a
/// placeholder for an empty paragraph (not inside a fence); drop it.
pub fn canonical_editor_markdown(markdown: &str) -> String {
    let canonical = IMAGE_RATIO_ALT
        .replace_all(markdown, |caps: &regex::Captures<'_>| {
            format!("![]({})", &caps[1])
        })
        .into_owned();
    if !canonical.to_ascii_lowercase().contains("<br") {
        return canonical;
    }
    let mut lines: Vec<&str> = Vec::new();
    let mut fence: Option<char> = None;
    for line in canonical.split('\n') {
        if let Some(caps) = FENCE_MARKER.captures(line) {
            let marker = caps[1].chars().next().unwrap_or('`');
            if fence.is_none() {
                fence = Some(marker);
            } else if fence == Some(marker) {
                fence = None;
            }
        }
        if fence.is_none() && BR_TAG_LINE.is_match(line) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_locks_read_only() {
        let src = "---\ntitle: x\n---\n\nbody\n";
        let issue = unsafe_round_trip(src, src).expect("front matter");
        assert_eq!(issue.reason, "YAML front matter");
        assert_eq!(issue.line, 1);
        assert!(readonly_notice(&issue).contains("第 1 行含YAML front matter"));
    }

    #[test]
    fn raw_html_reports_its_line() {
        let src = "line one\n\n<div class=\"x\">hi</div>\n";
        let issue = unsafe_round_trip(src, src).expect("html");
        assert_eq!(issue.reason, "原始 HTML");
        assert_eq!(issue.line, 3);
        assert!(readonly_notice(&issue).starts_with("此笔记第 3 行含原始 HTML，已设为只读"));
    }

    #[test]
    fn autolinks_escaped_tags_and_br_are_not_html() {
        let src = "see <https://example.com> or <user@host>\n\\<VirtualHost *:80\\>\nline<br>break\n<br />\n";
        assert_eq!(unsafe_round_trip(src, src), None);
    }

    #[test]
    fn code_is_masked_before_the_html_check() {
        let src = "text\n```html\n<div>kept literal</div>\n```\n`<span>x</span>`\n";
        assert_eq!(unsafe_round_trip(src, src), None);
        // A line number after a fenced block still accounts for its lines.
        let mixed = "```\n<div>\n```\n\n<p>real</p>\n";
        let issue = unsafe_round_trip(mixed, mixed).expect("real html after fence");
        assert_eq!(issue.line, 5);
    }

    #[test]
    fn joplin_ids_must_survive() {
        let id = "0123456789abcdef0123456789abcdef";
        let src = format!("![x](:/{id}) and :/{id}\n");
        let round = "![x](:/missing)\n";
        let issue = unsafe_round_trip(&src, round).expect("id mismatch");
        assert_eq!(issue.reason, "Joplin 附件或内部笔记链接");
        assert_eq!(issue.line, 0);
        assert!(readonly_notice(&issue).contains("打字机视图无法无损还原"));
    }

    #[test]
    fn substantial_shrink_is_flagged_but_small_rewrites_are_not() {
        let long = "word ".repeat(400);
        let half: String = long.chars().take(long.chars().count() / 2).collect();
        let issue = unsafe_round_trip(&long, &half).expect("loss");
        assert_eq!(issue.reason, "部分内容");
        let nearly = &long[..long.len() - 20];
        assert_eq!(unsafe_round_trip(&long, nearly), None);
    }

    #[test]
    fn table_padding_and_autolink_shrink_are_not_content_loss() {
        let url = format!("https://example.com/{}", "segment/".repeat(80));
        let src = format!(
            "| 名称        | 链接 |\n|-------------|---------------------------|\n|    |   |\n\n[{url}]({url})\n"
        );
        let round = format!("| 名称 | 链接 |\n| --- | --- |\n|  |  |\n\n<{url}>\n");
        assert!(src.chars().count() > round.chars().count() * 2);
        assert_eq!(unsafe_round_trip(&src, &round), None);
        // Dropping real text is still a loss.
        let filler = "正文内容".repeat(60);
        let src2 = format!("{src}\n\n{filler}");
        let round2 = format!("{round}\n\n正文");
        assert_eq!(
            unsafe_round_trip(&src2, &round2),
            Some(RoundTripIssue {
                reason: "部分内容",
                line: 0
            })
        );
    }

    #[test]
    fn canonical_markdown_drops_placeholder_lines_outside_fences() {
        let src = "a\n\n<br />\n\nb\n```\n<br />\n```\n![1.00](:/0123456789abcdef0123456789abcdef)\n";
        let canonical = canonical_editor_markdown(src);
        assert!(canonical.contains("a\n\n\nb\n"));
        assert!(canonical.contains("```\n<br />\n```"));
        assert!(canonical.contains("![](:/0123456789abcdef0123456789abcdef)"));
        assert!(!canonical.contains("![1.00]"));
    }

    /// Manual audit against a copy of the real note library: how many notes
    /// would the typewriter view lock read-only, and how many would merely be
    /// re-formatted? Run with:
    /// `cargo test -p joplin-gpui scan_real_notes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn scan_real_notes() {
        use gpui_kit::*;
        use markdown_editor::BlockEditorState;
        use std::collections::BTreeMap;
        use std::fs;

        let Some(real) = std::env::var_os("APPDATA")
            .map(|p| std::path::PathBuf::from(p).join("joplin-rs").join("notes.sqlite"))
        else {
            eprintln!("no APPDATA; skipping");
            return;
        };
        if !real.exists() {
            eprintln!("no database at {}; skipping", real.display());
            return;
        }
        let dir = std::env::temp_dir().join("joplin-roundtrip-scan");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::copy(&real, dir.join("notes.sqlite")).unwrap();
        for ext in ["-wal", "-shm"] {
            let src = real.with_file_name(format!("notes.sqlite{ext}"));
            if src.exists() {
                let _ = fs::copy(&src, dir.join(format!("notes.sqlite{ext}")));
            }
        }
        // SAFETY: this ignored test runs alone in its process.
        unsafe {
            std::env::set_var(joplin_core::paths::DATA_DIR_ENV, &dir);
        }
        let state = joplin_core::state::AppState::init().expect("init state");
        let notes = joplin_core::commands::list_notes(&state, None, None, None, None)
            .expect("list notes");
        eprintln!("notes in library: {}", notes.len());

        struct Root;
        impl Render for Root {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        let mut test_cx = gpui_kit::TestAppContext::single();
        let (root, cx) = test_cx.add_window_view(|_, _| Root);
        let _ = root;

        let preview = |s: &str| -> String {
            s.chars().take(90).collect::<String>().replace('\n', "\\n")
        };
        let mut locked = 0usize;
        let mut normalized = 0usize;
        let mut clean = 0usize;
        let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
        let mut samples: Vec<String> = Vec::new();
        for summary in &notes {
            let Ok(note) = joplin_core::commands::get_note(&state, summary.id.clone()) else {
                continue;
            };
            let body = note.body.clone();
            let round = cx.update(|window, cx| {
                cx.new(|cx| BlockEditorState::new(window, cx).with_source(&body))
                    .read(cx)
                    .source()
            });
            if let Some(issue) = unsafe_round_trip(&body, &round) {
                locked += 1;
                *reasons
                    .entry(format!(
                        "{} @{}",
                        issue.reason,
                        if issue.line > 0 { "line" } else { "doc" }
                    ))
                    .or_default() += 1;
                if samples.len() < 15 {
                    samples.push(format!(
                        "[只读 {} 第{}行] {} :: {}",
                        issue.reason,
                        issue.line,
                        note.title,
                        preview(&body)
                    ));
                }
            } else if canonical_editor_markdown(&body).replace("\r\n", "\n").trim()
                != canonical_editor_markdown(&round).replace("\r\n", "\n").trim()
            {
                normalized += 1;
                if normalized <= 15 {
                    samples.push(format!(
                        "[规范化] {} :: 原文 {} || 编辑器 {}",
                        note.title,
                        preview(&body),
                        preview(&round)
                    ));
                }
            } else {
                clean += 1;
            }
        }
        eprintln!(
            "total={} locked={} normalized={} clean={}",
            notes.len(),
            locked,
            normalized,
            clean
        );
        for (k, v) in &reasons {
            eprintln!("  {k}: {v}");
        }
        for s in &samples {
            eprintln!("{s}");
        }
    }
}
