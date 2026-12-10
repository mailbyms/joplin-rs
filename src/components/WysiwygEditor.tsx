import { useEffect, useRef, useState } from "react";
import { Crepe } from "@milkdown/crepe";
// classic.css only declares the --crepe-* palette. Component styles live in
// separate files: they position the toolbar, slash menu, link tooltip and
// block handle, hide inactive widgets, and drop the contenteditable focus
// ring. Without them every widget is a bare block stacked in document order.
// Import only the enabled features' sheets: latex.css would pull the whole
// KaTeX font set (~1 MB) into the bundle for a feature we explicitly disable.
import "@milkdown/crepe/theme/common/prosemirror.css";
import "@milkdown/crepe/theme/common/reset.css";
import "@milkdown/crepe/theme/common/block-edit.css";
import "@milkdown/crepe/theme/common/code-mirror.css";
import "@milkdown/crepe/theme/common/cursor.css";
import "@milkdown/crepe/theme/common/image-block.css";
import "@milkdown/crepe/theme/common/link-tooltip.css";
import "@milkdown/crepe/theme/common/list-item.css";
import "@milkdown/crepe/theme/common/placeholder.css";
import "@milkdown/crepe/theme/common/toolbar.css";
import "@milkdown/crepe/theme/common/table.css";
import "@milkdown/crepe/theme/common/top-bar.css";
import "@milkdown/crepe/theme/classic.css";
import { EditorView } from "@codemirror/view";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { parserCtx } from "@milkdown/kit/core";
import type { Ctx } from "@milkdown/kit/ctx";
import type { Node } from "@milkdown/kit/prose/model";
import { Plugin, PluginKey, TextSelection } from "@milkdown/kit/prose/state";
import type { EditorState, Transaction } from "@milkdown/kit/prose/state";
import { Decoration, DecorationSet } from "@milkdown/kit/prose/view";
import { $prose } from "@milkdown/kit/utils";
import { api } from "../api";
import { createResourceFromFile, resourceDataUrl } from "../attachments";

/** Fenced code blocks are CodeMirror instances, and Crepe ships them unthemed:
 *  the tokens fall back to a dark-editor palette that is unreadable on the
 *  light page the notes are rendered on. This is GitHub's code palette, which
 *  is what the rest of the typography follows (see `github.css`). */
const codeSurfaceTheme = EditorView.theme(
  {
    "&": { color: "#24292e", backgroundColor: "transparent" },
    ".cm-content": { caretColor: "#044289" },
    ".cm-gutters": { backgroundColor: "transparent", color: "#b3bac5", border: "none" },
    ".cm-activeLine": { backgroundColor: "transparent" },
    ".cm-activeLineGutter": { backgroundColor: "transparent" },
    // `!important` is load-bearing. CodeMirror's own base theme ships
    // `&dark.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground
    // { background: #233 }`, and that four-class selector outranks anything a
    // normal theme rule can produce — the view reports `dark` because Milkdown
    // creates it without a light theme, so selecting text in a code block used
    // to paint near-black behind near-black tokens. The source editor has the
    // same override for the same reason (see MarkdownEditor.tsx).
    "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": {
      backgroundColor: "#cbe3ff !important",
    },
  },
  { dark: false },
);

const codeSyntax = HighlightStyle.define([
  { tag: [tags.keyword, tags.modifier, tags.operatorKeyword, tags.controlKeyword], color: "#d73a49" },
  { tag: [tags.string, tags.special(tags.string), tags.regexp], color: "#032f62" },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: "#6a737d", fontStyle: "italic" },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], color: "#005cc5" },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName)], color: "#6f42c1" },
  { tag: [tags.typeName, tags.className, tags.namespace, tags.attributeName], color: "#6f42c1" },
  { tag: [tags.tagName], color: "#22863a" },
  { tag: [tags.propertyName, tags.variableName], color: "#24292e" },
  { tag: [tags.heading], color: "#005cc5", fontWeight: "bold" },
  { tag: [tags.link, tags.url], color: "#032f62" },
  { tag: [tags.emphasis], fontStyle: "italic" },
  { tag: [tags.strong], fontWeight: "bold" },
  { tag: [tags.meta, tags.punctuation, tags.operator, tags.bracket], color: "#24292e" },
]);

interface Props {
  value: string;
  onChange: (next: string) => void;
  onOpenNote: (id: string) => void;
  onFallback: () => void;
  onError: (message: string) => void;
}

const JOPLIN_LINK = /^:\/([0-9a-fA-F]{32})$/;

/** Crepe serialises an image-block with the node's `ratio` (e.g. `![1.00]`)
 *  as the alt text. That is an editor implementation detail, not note content:
 *  stripping it keeps the Joplin body `![](:/id)` and stops the round-trip
 *  check from reporting a spurious "will normalise Markdown" notice. */
const IMAGE_RATIO_ALT = /!\[\d+(?:\.\d+)?\]\(:\/([0-9a-fA-F]{32})\)/g;
function canonicalImageAlt(markdown: string): string {
  return markdown.replace(IMAGE_RATIO_ALT, (_match, id: string) => `![](:/${id})`);
}

/**
 * `preset-commonmark` keeps an empty paragraph by serialising it as a lone
 * `<br />` html node (its `EMPTY_LINE_PLACEHOLDER`); `remarkPreserveEmptyLine`
 * folds that back into an empty paragraph when parsing. Pressing Enter twice
 * therefore makes `getMarkdown()` emit `<br />` on its own line.
 *
 * Saving that literal is wrong twice over: it pollutes the Markdown synced to
 * Joplin, and the raw-HTML guard below locks the note read-only on the next
 * open ("第 x 行含原始 HTML"). Drop placeholder lines from the body so it stays
 * plain Markdown. A `<br />` inside a fenced code block is user content and
 * must survive, hence the fence tracking; a hand-written inline `<br>` is not
 * a whole line and is untouched as well.
 */
const BR_PLACEHOLDER = /<br\s*\/?\s*>/gi;
const BR_PLACEHOLDER_LINE = /^[ \t]*<br\s*\/?>[ \t]*$/i;
const FENCE_MARKER = /^\s*(`{3,}|~{3,})/;

function canonicalEditorMarkdown(markdown: string): string {
  const canonical = canonicalImageAlt(markdown);
  if (!/<br/i.test(canonical)) return canonical;
  const lines: string[] = [];
  let fence = "";
  for (const line of canonical.split("\n")) {
    const marker = FENCE_MARKER.exec(line)?.[1]?.[0];
    if (marker) {
      if (!fence) fence = marker;
      else if (fence === marker) fence = "";
    }
    if (!fence && BR_PLACEHOLDER_LINE.test(line)) continue;
    lines.push(line);
  }
  return lines.join("\n");
}

/**
 * `mdast-util-to-markdown` escapes every backtick that ends up in a text node
 * (`` becomes `` \`\` ``). The escape is *correct* for literal backticks that
 * could otherwise pair up into a code span, but it is also what the user sees
 * in 源码 mode and in the `.md` synced to the server: type two backticks, get
 * `\`\`` back, and it looks like the format was never recognised at all.
 *
 * Relax the escapes only when the relaxed text re-parses to exactly the same
 * document, so the cases that genuinely need the escape keep it. This runs on
 * every markdown update, hence the cheap `\\`` pre-check.
 */
function relaxBacktickEscapes(markdown: string, ctx: Ctx): string {
  if (!markdown.includes("\\`")) return markdown;
  const relaxed = markdown.replace(/\\`/g, "`");
  try {
    const parse = ctx.get(parserCtx);
    if (parse(relaxed).eq(parse(markdown))) return relaxed;
  } catch {
    // A parser that refuses the relaxed text simply keeps the escaped form.
  }
  return markdown;
}

/** Character at `pos`, or "" at a document or text-block edge. */
function charAt(doc: Node, pos: number): string {
  if (pos < 0 || pos >= doc.content.size) return "";
  return doc.textBetween(pos, pos + 1, "\n", "\n");
}

/** Position of the backtick that opened the span ending at `from`, if any. */
function openingBacktick(doc: Node, from: number): number | null {
  const start = doc.resolve(from).start();
  for (let pos = from - 1; pos >= start; pos -= 1) {
    if (charAt(doc, pos) === "`") return pos;
  }
  return null;
}

/**
 * The pair the pairing plugin just inserted is *literal text* — it only turns
 * into an `inlineCode` mark once the closing backtick is typed. Rendering it as
 * two grey ticks with a caret between them reads as "the format was not
 * recognised", which is the whole complaint this feature exists to fix, so a
 * decoration paints the pair as the code chip it is about to become. Nothing is
 * added to the document: the decoration disappears the moment the pair resolves
 * (or the caret leaves it), so the Markdown stays `` ` ` ``-free.
 *
 * Only the tracked pair is painted — a note that already contains literal
 * backticks keeps looking like plain text.
 */
function pendingCodeChip(
  state: EditorState,
  pair: PendingPair | null,
): DecorationSet | null {
  if (!pair) return null;
  const { from, to } = pair;
  if (from < 0 || to >= state.doc.content.size) return null;
  if (charAt(state.doc, from) !== "`" || charAt(state.doc, to) !== "`") return null;
  if (state.doc.resolve(from).parent.type.spec.code) return null;

  const decorations = [
    Decoration.inline(from, to + 1, { class: "md-tick-chip" }),
    Decoration.inline(from, from + 1, { class: "md-tick" }),
    Decoration.inline(to, to + 1, { class: "md-tick" }),
  ];
  return DecorationSet.create(state.doc, decorations);
}

/**
 * Typora-style backtick pairing. ProseMirror's own input rule only fires once a
 * *closing* backtick arrives, so an opening run stays literal text, gets
 * escaped by the serialiser, and the note ends up with `\`\`` in it. Typing a
 * backtick now inserts the closing one immediately and puts the caret between
 * them, so ` + x + ` becomes inline code by simply typing the text.
 *
 * The inserted pair is tracked in plugin state: while the caret is between the
 * ticks the pair is painted as a code chip, and the moment the caret leaves it
 * the pair is folded into a real `inlineCode` mark. That last step matters —
 * without it, typing ` + text and then clicking away would leave literal ticks
 * behind and the serialiser would save them as `\`text\``.
 *
 * Inside an existing code span a backtick is content and is inserted literally;
 * Backspace removes an empty pair in one go. A backtick typed into the empty
 * pair is not a closing delimiter — it grows the pair to ``` so that the next
 * Enter opens a fenced block.
 */
type PendingPair = { from: number; to: number };

/**
 * Turn a pending pair into a real `inlineCode` mark (or drop it when empty).
 *
 * The pair can end up straddling a block boundary: pressing Enter between the
 * ticks splits the paragraph first, leaving `` `abc `` in one block and the
 * closing tick in the next. In that case only the part inside the first block
 * can become code; the stray closing tick is removed so the note never keeps a
 * lone backtick that the serialiser would escape.
 */
function foldPending(
  state: EditorState,
  pair: PendingPair,
  key: PluginKey<PendingPair | null>,
): Transaction | null {
  const { from, to } = pair;
  const mark = state.schema.marks.inlineCode;
  if (!mark) return null;
  if (charAt(state.doc, from) !== "`") return null;

  const blockEnd = state.doc.resolve(from).end();
  const crossesBlock = to > blockEnd;
  const innerEnd = Math.min(to, blockEnd);
  const inner = state.doc.textBetween(from + 1, innerEnd, "\n");
  if (inner.includes("\n")) return null;

  const tr = state.tr;
  if (crossesBlock) {
    // A tick pushed into the next block by Enter is a stray character.
    tr.delete(to, to + 1);
  }
  if (inner) {
    // Both delimiters go, not just the opening one: `abc` must become
    // code("abc"), never code("abc") followed by a literal tick that the
    // serialiser would escape as `\``.
    const end = crossesBlock ? innerEnd : to + 1;
    tr.replaceWith(from, end, state.schema.text(inner, [mark.create()]));
  } else if (crossesBlock) {
    tr.delete(from, from + 1);
  } else {
    tr.delete(from, to + 1);
  }
  tr.setMeta(key, null);
  return tr;
}

function backtickPairing(): Plugin<PendingPair | null> {
  const key = new PluginKey<PendingPair | null>("joplin-rs-backtick-pairing");
  const pending = (state: EditorState) => key.getState(state);

  return new Plugin<PendingPair | null>({
    key,
    state: {
      init: () => null,
      apply(tr, value) {
        const meta = tr.getMeta(key) as PendingPair | null | undefined;
        if (meta !== undefined) return meta;
        if (!value) return null;
        const from = tr.mapping.map(value.from, -1);
        const to = tr.mapping.map(value.to, 1);
        if (to - from < 1) return null;
        if (charAt(tr.doc, from) !== "`") return null;
        if (charAt(tr.doc, to) !== "`") return null;
        return { from, to };
      },
    },
    appendTransaction(_trs, _old, newState) {
      const pair = pending(newState);
      if (!pair) return null;
      // Once the pair straddles two blocks the caret can no longer be "inside"
      // it in any meaningful way — Enter has already committed the split.
      const crosses = pair.to > newState.doc.resolve(pair.from).end();
      const sel = newState.selection;
      if (!crosses && sel.from > pair.from && sel.to <= pair.to) return null;
      return foldPending(newState, pair, key);
    },
    props: {
      decorations(state) {
        return pendingCodeChip(state, pending(state) ?? null);
      },
      handleDOMEvents: {
        // Clicking into the title box moves the DOM focus without changing the
        // ProseMirror selection, so `appendTransaction` never runs and the
        // literal ticks would be serialised as `\`text\``. Fold on the way out.
        blur(view) {
          const pair = pending(view.state);
          if (!pair) return false;
          const tr = foldPending(view.state, pair, key);
          if (tr) view.dispatch(tr);
          return false;
        },
      },
      handleTextInput(view, from, to, text) {
        if (text !== "`") return false;
        const { state } = view;
        const inlineCode = state.schema.marks.inlineCode;
        if (!inlineCode) return false;
        // A backtick inside a code span is content, not a delimiter, and a code
        // block holds no marks at all — only prose gets paired.
        if (state.doc.resolve(from).parent.type.spec.code) return false;
        if (from > 0 && state.doc.rangeHasMark(from - 1, from, inlineCode)) {
          // Insert it *with* the mark. At the very end of a code span the
          // default insertion drops the mark, so the tick would land outside
          // the span and be saved escaped as `\``. The stored mark keeps the
          // text typed next inside the span as well.
          const mark = inlineCode.create();
          const tr = state.tr.insertText("`", from);
          tr.addMark(from, from + 1, mark);
          tr.setStoredMarks([mark]);
          view.dispatch(tr);
          return true;
        }

        if (from === to) {
          const next = charAt(state.doc, from);
          if (next === "`") {
            const prev = charAt(state.doc, from - 1);
            if (prev !== "`") {
              // Closing an auto-inserted pair: "`x|`" becomes code("x").
              const open = openingBacktick(state.doc, from);
              if (open !== null) {
                const inner = state.doc.textBetween(open + 1, from, "\n");
                if (inner) {
                  const node = state.schema.text(inner, [inlineCode.create()]);
                  const tr = state.tr.replaceWith(open, from + 1, node);
                  tr.setSelection(TextSelection.create(tr.doc, open + inner.length));
                  tr.setMeta(key, null);
                  view.dispatch(tr);
                  return true;
                }
              }
            }
            // The pair is still empty, so this second backtick is not closing
            // anything: the user is reaching for a fence. Grow the pair into
            // three literal backticks and leave the caret after them, so the
            // very next Enter opens a code block.
            const tr = state.tr.replaceWith(
              from - 1,
              from + 1,
              state.schema.text("```"),
            );
            tr.setSelection(TextSelection.create(tr.doc, from + 2));
            tr.setMeta(key, null);
            view.dispatch(tr);
            return true;
          }
          // Growing a run at the start of the line. Three backticks are already
          // a complete fence marker, so further presses are swallowed rather
          // than growing it to four, which no longer opens a code block.
          const $pos = state.doc.resolve(from);
          const before = state.doc.textBetween($pos.start(), from, "\n");
          if (/^```$/.test(before) && $pos.parentOffset === $pos.parent.content.size) {
            return true;
          }
          // Pairing here would turn three backticks into four and the fence
          // input rule would leave one behind inside the code block.
          if (charAt(state.doc, from - 1) === "`") return false;
        }

        if (from !== to) {
          view.dispatch(state.tr.addMark(from, to, inlineCode.create()));
          return true;
        }

        const tr = state.tr.insertText("``", from);
        tr.setSelection(TextSelection.create(tr.doc, from + 1));
        tr.setMeta(key, { from, to: from + 1 });
        view.dispatch(tr);
        return true;
      },
      handleKeyDown(view, event) {
        const { state } = view;
        if (event.key === "Enter" && !event.shiftKey && !event.metaKey && !event.ctrlKey) {
          // `textblockTypeInputRule` only listens to text input, so pressing
          // Enter after ``` would just split the paragraph and leave the ticks
          // in the body. Promote the fence to a real code block here.
          const { $from, empty } = state.selection;
          const codeBlock = state.schema.nodes.code_block;
          if (empty && codeBlock && $from.parent.type !== codeBlock) {
            const text = $from.parent.textContent;
            const fence = /^```([a-z]*)$/.exec(text);
            if (fence && $from.parentOffset === text.length) {
              const start = $from.start();
              const tr = state.tr.delete(start, start + text.length);
              tr.setBlockType(start, start, codeBlock, { language: fence[1] });
              view.dispatch(tr);
              return true;
            }
          }
          return false;
        }
        if (event.key !== "Backspace") return false;
        const { from, empty } = state.selection;
        if (!empty) return false;
        if (charAt(state.doc, from - 1) !== "`" || charAt(state.doc, from) !== "`") {
          return false;
        }
        view.dispatch(state.tr.delete(from - 1, from + 1));
        return true;
      },
    },
  });
}

/**
 * Blanks fenced blocks and inline code **in place** — every character becomes a
 * space but line breaks stay — so a match offset in the result still maps back
 * to the line the user sees in 源码 mode. (`unsafeRoundTrip` used to strip code
 * out entirely, which was fine for a yes/no answer but lost the position.)
 */
function maskCode(src: string): string {
  const blank = (m: string) => m.replace(/[^\n]/g, " ");
  return src
    .replace(/```[\s\S]*?```/g, blank)
    .replace(/~~~[\s\S]*?~~~/g, blank)
    .replace(/`[^`\n]*`/g, blank);
}

/** 1-based line number of `index` inside `text`. */
function lineOf(text: string, index: number): number {
  return text.slice(0, index).split("\n").length;
}

function joplinIds(src: string): string {
  return (src.match(/:\/[0-9a-fA-F]{32}/g) ?? []).sort().join(",");
}

export interface RoundTripIssue {
  /** What the 打字机 view cannot preserve, e.g. "原始 HTML". */
  reason: string;
  /** 1-based source line when the culprit is locatable, 0 otherwise. */
  line: number;
}

/**
 * What counts as raw HTML: `<!--`, `<!DOCTYPE`, or a real tag — `<` + name +
 * (space | `/` | `>`). The shape matters: `<https://…>` and `<user@host>` are
 * Markdown autolinks, which remark parses to a link and serialises back
 * unchanged, so treating them as HTML locked dozens of perfectly safe notes
 * into read-only. A tag name is followed by `:` or `@` in those, never by
 * whitespace, a slash or `>`.
 *
 * The `(?<!\\)` skips escaped brackets (`\<VirtualHost …\>`), which are literal
 * text in Markdown — Apache/nginx config snippets in notes are usually written
 * that way and are not HTML at all. A lone `<br>` is excluded separately in
 * `unsafeRoundTrip`: it is Milkdown's empty-paragraph placeholder, not markup
 * the round-trip could lose.
 */
const HTML_TAG = /(?<!\\)(?:<!--|<![A-Za-z]|<\/?[A-Za-z][A-Za-z0-9-]*(?=[\s/>]))/;

/**
 * Milkdown parses Markdown with remark and serialises it back, which rewrites
 * formatting. Cosmetic rewriting is fine, but silently dropping content is not:
 * the result would be saved to SQLite and then propagated to every other device
 * over WebDAV. Refuse to write back whenever a round-trip loses anything.
 */
export function unsafeRoundTrip(src: string, round: string): RoundTripIssue | null {
  if (/^---\r?\n[\s\S]*?\r?\n---(?:\r?\n|$)/.test(src)) {
    return { reason: "YAML front matter", line: 1 };
  }
  const masked = maskCode(src);
  // `<br>` in any spelling is either Milkdown's empty-line placeholder or a
  // hand-written break that remark keeps as an html node. Neither is markup
  // the round-trip would swallow, so blank it before the guard — otherwise a
  // note saved after pressing Enter twice is locked read-only on next open.
  // Replace with equal-length spaces so match offsets / line numbers survive.
  const prose = masked.replace(BR_PLACEHOLDER, (m) => " ".repeat(m.length));
  const html = HTML_TAG.exec(prose);
  if (html) {
    return { reason: "原始 HTML", line: lineOf(prose, html.index) };
  }
  if (joplinIds(src) !== joplinIds(round)) {
    return { reason: "Joplin 附件或内部笔记链接", line: 0 };
  }
  // remark escaping and list normalisation usually make the text slightly
  // LONGER, which is harmless. Only a substantial shrink means nodes were
  // actually dropped, so a symmetric length delta produced too many false
  // positives on notes with tables or long link URLs.
  const loss = src.length - round.length;
  if (loss > Math.max(200, src.length * 0.25)) {
    return { reason: "部分内容", line: 0 };
  }
  return null;
}

/** The banner text. A locatable issue names the line so 源码 mode can jump to it. */
export function readonlyNotice(issue: RoundTripIssue): string {
  return issue.line > 0
    ? `此笔记第 ${issue.line} 行含${issue.reason}，已设为只读以保护原文。请用「源码」模式编辑。`
    : `此笔记含${issue.reason}，打字机视图无法无损还原，已设为只读以保护原文。请用「源码」模式编辑。`;
}

/**
 * WYSIWYG editing via Milkdown/ProseMirror. The UI labels this view "打字机",
 * but the behaviour is plain Typora-style live preview — no extra scrolling
 * or caret logic.
 * The Markdown string is the single source of truth: this component is mounted
 * with `key={note.id}`, so switching notes or modes simply destroys and
 * recreates the editor. There is no caret/document synchronisation with the
 * CodeMirror source editor.
 */
export default function WysiwygEditor({
  value,
  onChange,
  onOpenNote,
  onFallback,
  onError,
}: Props) {
  const host = useRef<HTMLDivElement>(null);
  const onChangeRef = useRef(onChange);
  const onOpenNoteRef = useRef(onOpenNote);
  const onErrorRef = useRef(onError);
  onChangeRef.current = onChange;
  onOpenNoteRef.current = onOpenNote;
  onErrorRef.current = onError;
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    let cancelled = false;
    let ready = false;
    let destroyed = false;
    let lastMarkdown = value;
    let observer: MutationObserver | null = null;
    const blobCache = new Map<string, string>();

    const crepe = new Crepe({
      root: el,
      defaultValue: value,
      features: {
        [Crepe.Feature.AI]: false,
        [Crepe.Feature.Latex]: false,
      },
      featureConfigs: {
        [Crepe.Feature.CodeMirror]: {
          theme: [codeSurfaceTheme, syntaxHighlighting(codeSyntax)],
        },
        // Crepe's "virtual caret" is an absolutely positioned widget whose
        // top/left are measured once and only refreshed on selection changes
        // or a resize of the editor box. CodeMirror code blocks mount
        // asynchronously (and gain a horizontal scrollbar), so the paragraph
        // below them moves down after the caret was placed; short notes stay at
        // `.ProseMirror { min-height: 60vh }`, so the editor box does not
        // resize either and the fake caret is not recomputed — it stays above
        // "Please enter...". The native caret always tracks the text position.
        // The Cursor feature stays enabled for gap/drop cursors — only its
        // virtual caret is switched off.
        [Crepe.Feature.Cursor]: { virtual: false },
        // Crepe's built-in uploader would inline a `data:` URL that never
        // becomes a Joplin resource. Route every entry point (block menu's
        // "图片", inline upload button, paste and file drop — they all end up in
        // this uploader) through our own resource creator instead.
        [Crepe.Feature.ImageBlock]: {
          onUpload: async (file: File) => {
            try {
              return await createResourceFromFile(file);
            } catch (e) {
              onErrorRef.current(`插入图片失败：${String(e)}`);
              throw e;
            }
          },
          // Keep `:/id` as the serialised src while showing real bytes in the
          // DOM. Without this the image loads as a broken relative URL.
          proxyDomURL: (url: string) => resourceDataUrl(url),
          blockUploadButton: "选择文件",
          blockConfirmButton: "确定",
          blockCaptionPlaceholderText: "图片说明",
          blockUploadPlaceholderText: "或粘贴图片链接",
          inlineUploadButton: "选择文件",
          inlineConfirmButton: "确定",
          inlineUploadPlaceholderText: "或粘贴图片链接",
        },
        // The block menu is what the "+" handle and a leading "/" open. Crepe
        // hard-codes its labels in English; only the label changes here — the
        // icons, the group order and the commands stay Crepe's own. Math is
        // absent because the Latex feature is off above.
        [Crepe.Feature.BlockEdit]: {
          textGroup: {
            label: "文本",
            text: { label: "正文" },
            h1: { label: "标题 1" },
            h2: { label: "标题 2" },
            h3: { label: "标题 3" },
            h4: { label: "标题 4" },
            h5: { label: "标题 5" },
            h6: { label: "标题 6" },
            quote: { label: "引用" },
            divider: { label: "分割线" },
          },
          listGroup: {
            label: "列表",
            bulletList: { label: "无序列表" },
            orderedList: { label: "有序列表" },
            taskList: { label: "任务列表" },
          },
          advancedGroup: {
            label: "插入",
            image: { label: "图片" },
            codeBlock: { label: "代码块" },
            table: { label: "表格" },
          },
        },
      },
    });

    // Registered next to Crepe's own plugins (must happen before `create()`).
    // The inline-code input rule still runs first when it can match; this only
    // fills the gap it leaves — an opening backtick with no closing one yet.
    crepe.editor.use($prose(() => backtickPairing()));

    // `on` must be called before `create()`. The first markdownUpdated event
    // fires while the initial document is parsed; `ready` stays false until the
    // round-trip check has passed, so switching modes never rewrites a note.
    crepe.on((listener) => {
      listener.markdownUpdated((ctx, markdown) => {
        if (!ready || cancelled) return;
        const next = relaxBacktickEscapes(canonicalEditorMarkdown(markdown), ctx);
        if (next === lastMarkdown) return;
        lastMarkdown = next;
        onChangeRef.current(next);
      });
    });

    // Joplin stores attachments as `:/<32 hex>`. Keep that token in the
    // ProseMirror document (so serialisation round-trips) and only swap the DOM
    // image source for base64 bytes fetched over IPC.
    const patchJoplinLinks = () => {
      el.querySelectorAll<HTMLImageElement>('img[src^=":/"]').forEach((img) => {
        const match = JOPLIN_LINK.exec(img.getAttribute("src") ?? "");
        if (!match) return;
        const id = match[1];
        const cached = blobCache.get(id);
        if (cached) {
          img.src = cached;
          return;
        }
        if (img.dataset.pending === id) return;
        img.dataset.pending = id;
        void api
          .readResource(id)
          .then((resource) => {
            if (cancelled) return;
            const url = `data:${resource.mime};base64,${resource.base64}`;
            blobCache.set(id, url);
            img.src = url;
          })
          .catch(() => {
            /* a missing blob simply stays as an unloaded image */
          });
      });
    };

    // Internal note links use the same `:/id` form; open them inside the app.
    const onClick = (event: MouseEvent) => {
      const anchor = (event.target as HTMLElement | null)?.closest("a");
      const match = JOPLIN_LINK.exec(anchor?.getAttribute("href") ?? "");
      if (!match) return;
      event.preventDefault();
      event.stopPropagation();
      onOpenNoteRef.current(match[1]);
    };

    const afterCreate = () => {
      // Same relaxation as the save path, on both sides: a body saved before
      // this change holds `\`\`` while the editor now serialises `` — comparing
      // the raw strings would report a bogus "will normalise Markdown" notice
      // (and the note would keep the escape until it was edited).
      const round = relaxBacktickEscapes(crepe.getMarkdown(), crepe.editor.ctx);
      const stored = relaxBacktickEscapes(value, crepe.editor.ctx);
      const issue = unsafeRoundTrip(value, round);
      if (issue) {
        setNotice(readonlyNotice(issue));
        crepe.setReadonly(true);
      } else {
        if (
          canonicalEditorMarkdown(round).replace(/\r\n/g, "\n").trim() !==
          canonicalEditorMarkdown(stored).replace(/\r\n/g, "\n").trim()
        ) {
          setNotice(
            "该视图会规范化 Markdown 排版（列表符号、空行等），内容不会丢失。",
          );
        }
        ready = true;
      }
      observer = new MutationObserver(patchJoplinLinks);
      observer.observe(el, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ["src"],
      });
      patchJoplinLinks();
    };

    el.addEventListener("click", onClick, true);
    void crepe
      .create()
      .then(() => {
        if (cancelled) {
          destroyed = true;
          void crepe.destroy();
          return;
        }
        try {
          afterCreate();
        } catch (e) {
          setNotice(`编辑器初始化异常：${String(e)}`);
          crepe.setReadonly(true);
        }
      })
      .catch((e) => setNotice(`编辑器加载失败：${String(e)}`));

    return () => {
      cancelled = true;
      ready = false;
      observer?.disconnect();
      el.removeEventListener("click", onClick, true);
      if (!destroyed) {
        destroyed = true;
        void crepe.destroy();
      }
    };
    // Remounted by key when the note changes, exactly like MarkdownEditor.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div className="wysiwyg-wrap">
      {notice && (
        <div className="wysiwyg-notice">
          <span>{notice}</span>
          <button type="button" onClick={onFallback}>
            切回源码
          </button>
        </div>
      )}
      <div className="wysiwyg-host" ref={host} />
    </div>
  );
}
