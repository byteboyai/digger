import { Annotation, Compartment, EditorState, StateEffect, Transaction, type Range } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType, keymap } from "@codemirror/view";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { syntaxTree } from "@codemirror/language";
import { history, historyKeymap, undo } from "@codemirror/commands";
import type { Engine, RustApi } from "./engine";
import { RustSync, fnv, type SyncState } from "./rust-sync";
import { currentEntry, outlineEntries } from "./outline";
import { Footnote } from "./footnote";

class ImageWidget extends WidgetType {
  constructor(readonly src: string, readonly alt: string) { super(); }
  eq(o: ImageWidget) { return o.src === this.src && o.alt === this.alt; }
  toDOM() {
    const i = document.createElement("img");
    i.src = this.src; i.alt = this.alt; i.style.maxWidth = "100%"; i.style.verticalAlign = "middle";
    return i;
  }
}
class HrWidget extends WidgetType {
  toDOM() { const h = document.createElement("hr"); return h; }
}

const refresh = StateEffect.define<null>();

/** marks a transaction that applies a change which came from Rust (an Agent patch): it must not be sent back */
const fromRust = Annotation.define<boolean>();

/** When set, the "block that holds the caret" comes from Rust, not from the editor's own tree. */
let rustTops: () => { from: number; to: number }[] | null = () => null;
const hide = Decoration.replace({});

/** Live preview: syntax is hidden except in the top-level block that holds the selection. */
function build(view: EditorView): DecorationSet {
  const { state } = view;
  const tree = syntaxTree(state);
  const active: { from: number; to: number }[] = [];
  const tops = rustTops() ?? (() => { const t: { from: number; to: number }[] = []; for (let n = tree.topNode.firstChild; n; n = n.nextSibling) t.push({ from: n.from, to: n.to }); return t; })();
  for (const n of tops) {
    if (state.selection.ranges.some((r) => r.from <= n.to && r.to >= n.from)) active.push({ from: n.from, to: n.to });
  }
  const isActive = (from: number, to: number) => active.some((a) => from >= a.from && to <= a.to);
  const out: Range<Decoration>[] = [];
  const doc = state.doc;
  const hideRange = (from: number, to: number) => { if (to > from) out.push(hide.range(from, to)); };
  for (const vr of view.visibleRanges) {
    tree.iterate({
      from: vr.from, to: vr.to,
      enter: (node) => {
        const name = node.name;
        const h = /^ATXHeading(\d)$/.exec(name);
        if (h) out.push(Decoration.line({ class: `cm-h${h[1]}` }).range(doc.lineAt(node.from).from));
        if (name === "SetextHeading1" || name === "SetextHeading2") {
          out.push(Decoration.line({ class: "cm-h1" }).range(doc.lineAt(node.from).from));
        }
        if (name === "Emphasis") out.push(Decoration.mark({ class: "cm-em" }).range(node.from, node.to));
        if (name === "StrongEmphasis") out.push(Decoration.mark({ class: "cm-strong" }).range(node.from, node.to));
        if (name === "InlineCode") out.push(Decoration.mark({ class: "cm-icode" }).range(node.from, node.to));
        if (name === "FootnoteDefinition") {
          for (let p = doc.lineAt(node.from).number; p <= doc.lineAt(node.to).number; p++) {
            out.push(Decoration.line({ class: "cm-footnote" }).range(doc.line(p).from));
          }
        }
        if (name === "Blockquote") {
          for (let p = doc.lineAt(node.from).number; p <= doc.lineAt(node.to).number; p++) {
            out.push(Decoration.line({ class: "cm-quote" }).range(doc.line(p).from));
          }
        }
        const act = isActive(node.from, node.to);
        if (act) return;
        if (name === "HeaderMark") {
          const after = doc.sliceString(node.to, node.to + 1) === " " ? 1 : 0;
          if (doc.lineAt(node.from).from === node.from) hideRange(node.from, node.to + after);
          else hideRange(node.from, node.to);
        } else if (name === "EmphasisMark" || name === "CodeMark" && node.matchContext(["InlineCode"]) || name === "StrikethroughMark") {
          hideRange(node.from, node.to);
        } else if (name === "QuoteMark") {
          const after = doc.sliceString(node.to, node.to + 1) === " " ? 1 : 0;
          hideRange(node.from, node.to + after);
        } else if (name === "Link") {
          // [text](url "title"): hide the brackets and the destination, keep the text.
          const kids: { name: string; from: number; to: number }[] = [];
          for (let c = node.node.firstChild; c; c = c.nextSibling) kids.push({ name: c.name, from: c.from, to: c.to });
          const marks = kids.filter((k) => k.name === "LinkMark");
          if (marks.length >= 2) {
            hideRange(marks[0].from, marks[0].to);
            hideRange(marks[1].from, node.to);
            out.push(Decoration.mark({ class: "cm-link" }).range(marks[0].to, marks[1].from));
          }
        } else if (name === "Image") {
          const url = node.node.getChild("URL");
          const marks = node.node.getChildren("LinkMark");
          if (url && marks.length >= 2) {
            const alt = doc.sliceString(marks[0].to, marks[1].from);
            out.push(Decoration.replace({ widget: new ImageWidget(doc.sliceString(url.from, url.to), alt) }).range(node.from, node.to));
          }
          return false;
        } else if (name === "HorizontalRule") {
          out.push(Decoration.replace({ widget: new HrWidget() }).range(node.from, node.to));
        }
      },
    });
  }
  return Decoration.set(out, true);
}

const livePreview = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) { this.decorations = build(view); }
    update(u: ViewUpdate) {
      const forced = u.transactions.some((t) => t.effects.some((e) => e.is(refresh)));
      if (u.view.composing) {
        // Never rebuild structure under an IME composition; keep the decorations mapped and rebuild afterwards.
        if (u.docChanged) this.decorations = this.decorations.map(u.changes);
        return;
      }
      if (u.docChanged || u.selectionSet || u.viewportChanged || forced) this.decorations = build(u.view);
    }
  },
  {
    decorations: (v) => v.decorations,
    provide: (p) => EditorView.atomicRanges.of((view) => view.plugin(p)?.decorations ?? Decoration.none),
    eventHandlers: {
      compositionend(_e, view) { setTimeout(() => view.dispatch({ effects: refresh.of(null) }), 0); },
    },
  },
);

const theme = EditorView.theme({
  "&": { height: "100%", fontSize: "17px", backgroundColor: "var(--editor-bg)", color: "var(--editor-fg)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--editor-fg)" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection": { backgroundColor: "var(--editor-selection)" },
  ".cm-scroller": { fontFamily: '-apple-system, "PingFang SC", sans-serif', lineHeight: "1.8", padding: "24px 40px" },
  ".cm-content": { maxWidth: "720px", margin: "0 auto" },
  ".cm-h1": { fontSize: "1.6em", fontWeight: "700" },
  ".cm-h2": { fontSize: "1.35em", fontWeight: "700" },
  ".cm-h3": { fontSize: "1.15em", fontWeight: "700" },
  ".cm-em": { fontStyle: "italic" },
  ".cm-strong": { fontWeight: "700" },
  ".cm-icode": { fontFamily: "ui-monospace, monospace", background: "var(--editor-code)" },
  ".cm-link": { color: "var(--editor-link)", textDecoration: "underline" },
  ".cm-footnote": { fontSize: "0.9em", color: "var(--editor-muted)", borderLeft: "2px solid var(--editor-border)", paddingLeft: "10px" },
  ".cm-quote": { borderLeft: "3px solid var(--editor-border)", paddingLeft: "10px", color: "var(--editor-muted)" },
});

/** A small, first-party banner for a sync conflict: show the draft, let the author copy it or choose explicitly. */
type RecoveryBanner = {
  kind: "conflict" | "failed";
  snapshotText: string;
  draft: string;
  message?: string;
  retryable?: boolean;
};

function makeConflictBanner(actions: {
  resolveWithSnapshot: () => void;
  commitDraft: () => void;
  retrySync: () => void;
}): { show: (info: RecoveryBanner | null) => void } {
  let banner: HTMLDivElement | null = null;
  return {
    show(info) {
      if (!info) {
        banner?.remove();
        banner = null;
        return;
      }
      if (banner) banner.remove();
      banner = document.createElement("div");
      banner.id = "sync-conflict";
      banner.style.cssText = "position:fixed;left:16px;right:16px;bottom:16px;z-index:9999;background:var(--editor-bg);color:var(--editor-fg);border:1px solid var(--editor-border);border-radius:8px;padding:12px;box-shadow:0 6px 24px rgba(0,0,0,.18);font:14px/1.5 -apple-system,sans-serif";
      const title = document.createElement("div");
      title.textContent =
        info.kind === "failed"
          ? `同步已停止：${info.message ?? "恢复失败"}。本地草稿已保留。`
          : "同步失败：本地有未确认的修改。请选择保留你的草稿，或采用 Rust 保存的版本。";
      const draft = document.createElement("textarea");
      draft.readOnly = true;
      draft.value = info.draft;
      draft.style.cssText = "width:100%;height:96px;margin:8px 0;font:12px ui-monospace,monospace";
      const row = document.createElement("div");
      row.style.cssText = "display:flex;gap:8px;justify-content:flex-end";
      const mk = (label: string, fn: () => void) => {
        const b = document.createElement("button");
        b.textContent = label;
        b.onclick = fn;
        row.appendChild(b);
      };
      mk("复制草稿", () => void navigator.clipboard?.writeText(info.draft));
      if (info.kind === "failed") {
        if (info.retryable) mk("重试同步", () => actions.retrySync());
      } else {
        mk("采用 Rust 版本", () => actions.resolveWithSnapshot());
        mk("提交我的草稿", () => actions.commitDraft());
      }
      banner.append(title, draft, row);
      document.body.appendChild(banner);
    },
  };
}

/**
 * Shortcuts that must work wherever focus sits inside the editor, including the find panel:
 * these are DOM listeners on the editor root rather than keymap entries, which only see the content element.
 */
function bindHostShortcuts(view: EditorView, post: (o: unknown) => void) {
  view.dom.addEventListener("keydown", (event) => {
    if (event.defaultPrevented) return;
    const mod = event.metaKey || event.ctrlKey;
    if (!mod || event.altKey || event.shiftKey) return;
    const key = event.key.toLowerCase();
    if (key === "s") {
      // ⌘S in the text is the host's save: same path as the toolbar button, flush barrier included.
      event.preventDefault();
      post({ t: "save_request" });
    } else if (key === "/") {
      // ⌘/ asks the host to flip source / preview; the page never decides this on its own.
      event.preventDefault();
      post({ t: "toggle_source" });
    }
  });
}

export function createCm(post: (o: unknown) => void = () => {}): Engine {
  let view: EditorView;
  const conflictBanner = makeConflictBanner({
    resolveWithSnapshot: () => { sync.resolveWithSnapshot(); },
    commitDraft: () => { sync.commitDraft(); },
    retrySync: () => { sync.retrySync(); },
  });
  const showConflict = (info: RecoveryBanner | null) => conflictBanner.show(info);
  let sync: RustSync;
  let eventLog: (line: string) => void = () => {};
  /** 视图偏好(源码 / 预览、大纲)。宿主是唯一权威:页面只在收到 `view` 时改变它。 */
  let viewState: { source: boolean; outline: boolean } = { source: false, outline: false };
  /** 组字中收到的源码切换先挂起,`compositionend` 之后再生效,不打断组字。 */
  let pendingSource: boolean | null = null;
  /** 大纲栏(页面内右侧):数据只来自 `sync.blocks`,不做全文扫描。 */
  let outlineNav: HTMLElement | null = null;
  const setSourceMode = (source: boolean) => {
    view.dispatch({
      effects: [
        livePreviewCompartment.reconfigure(source ? [] : livePreview),
        // 切换前后光标所在行都留在可视区;正文、选区、撤销栈都不动。
        EditorView.scrollIntoView(view.state.selection.main.head, { y: "nearest" }),
      ],
    });
  };
  const applyView = (source: boolean, outline: boolean) => {
    const sourceChanged = source !== viewState.source;
    viewState = { source, outline };
    setOutlineVisible(outline);
    if (!sourceChanged) return;
    if (view.composing) {
      pendingSource = source;
      return;
    }
    setSourceMode(source);
  };
  const outlineElement = (): HTMLElement => {
    if (outlineNav) return outlineNav;
    outlineNav = document.createElement("nav");
    outlineNav.id = "outline";
    outlineNav.setAttribute("aria-label", "标题大纲");
    outlineNav.hidden = true;
    outlineNav.addEventListener("click", (event) => {
      const target = event.target as HTMLElement | null;
      const item = target?.closest<HTMLElement>("button[data-from]");
      if (!item) return;
      const from = Number(item.dataset.from);
      if (!Number.isFinite(from)) return;
      const line = view.state.doc.lineAt(from);
      view.dispatch({
        selection: { anchor: line.to },
        effects: EditorView.scrollIntoView(line.from, { y: "start" }),
      });
      view.focus();
      // 窄面板里大纲浮在正文上:点了就收起,把正文让出来。
      if (window.matchMedia("(max-width: 719px)").matches) post({ t: "toggle_outline" });
    });
    document.body.appendChild(outlineNav);
    return outlineNav;
  };
  const renderOutline = () => {
    if (!outlineNav || outlineNav.hidden) return;
    const entries = sync ? outlineEntries(sync.blocks) : [];
    const caret = view ? view.state.selection.main.head : 0;
    const current = currentEntry(entries, caret);
    outlineNav.textContent = "";
    if (entries.length === 0) {
      const empty = document.createElement("p");
      empty.className = "outline-empty";
      empty.textContent = "没有标题";
      outlineNav.appendChild(empty);
      return;
    }
    entries.forEach((entry, index) => {
      const item = document.createElement("button");
      item.type = "button";
      item.dataset.from = String(entry.from);
      item.dataset.level = String(entry.level);
      item.style.paddingLeft = `${6 + (entry.level - 1) * 12}px`;
      item.textContent = entry.text;
      item.title = entry.text;
      if (index === current) item.className = "current";
      outlineNav!.appendChild(item);
    });
  };
  const setOutlineVisible = (visible: boolean) => {
    const nav = outlineElement();
    nav.hidden = !visible;
    if (visible) renderOutline();
  };
  const rust: RustApi = {
    start(engine) { sync.start(engine); },
    async load(text) {
      sync.loading = true;
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text }, selection: { anchor: 0 } });
      sync.loading = false;
      rustTops = () => (sync.active ? sync.blocks : null);
      await sync.load(text);
    },
    settled: () => sync.settled(),
    blocks: () => sync.blocks,
    version: () => sync.version,
    rustHash: () => sync.hash,
    editorHash: () => fnv(view.state.doc.toString()),
    replace(from, to, insert) { view.dispatch({ changes: { from, to, insert } }); },
    caret(pos) { view.dispatch({ selection: { anchor: pos } }); },
    doc: () => view.state.doc.toString(),
    typed() { const r = view.state.selection.main; return sync.typed(r.from, r.to); },
    activeBlockFrom() { const b = sync.blockAt(view.state.selection.main.head); return b ? b.from : null; },
    rejects: () => sync.rejects,
    docLength16: () => sync.len16,
    agent(op) { post({ t: "agent", ...op }); },
    agentErrors: () => sync.agentErrors,
    undo() { undo(view); },
    pressKey(init) { view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init })); },
    composing: () => view.composing,
    pending: () => ({ inflight: sync.inflight, queued: !!sync.queued }),
    syncState: (): SyncState => sync.state,
    conflict: () => sync.conflictInfo ? { snapshotText: sync.conflictInfo.snapshot.text, draft: sync.conflictInfo.draft } : null,
    resolveWithSnapshot() { sync.resolveWithSnapshot(); },
    commitDraft() { sync.commitDraft(); },
    failure: () => sync.failureInfo,
    retrySync() { sync.retrySync(); },
    onEvent(cb) { eventLog = cb; },
    stats: () => ({ remoteApplied: sync.remoteApplied, remoteTransformed: sync.remoteTransformed }),
    viewState: () => ({ ...viewState }),
    setView(source, outline) { applyView(source, outline); },
    outline() {
      if (!outlineNav || outlineNav.hidden) return [];
      return Array.from(outlineNav.querySelectorAll<HTMLElement>("button[data-from]")).map((item) => ({
        level: Number(item.dataset.level),
        text: item.textContent ?? "",
        current: item.classList.contains("current"),
      }));
    },
    outlineEmpty: () => (outlineNav?.hidden ? null : (outlineNav?.querySelector(".outline-empty")?.textContent ?? null)),
    clickOutline(index) {
      const item = outlineNav?.querySelectorAll<HTMLElement>("button[data-from]")[index];
      if (!item) return false;
      item.click();
      return true;
    },
    detach() { sync.close("editor detached"); sync.active = false; rustTops = () => null; view.dispatch({ effects: refresh.of(null) }); },
  };
  const blocks = (s: EditorState) => {
    const out: { from: number; to: number }[] = [];
    for (let n = syntaxTree(s).topNode.firstChild; n; n = n.nextSibling) out.push({ from: n.from, to: n.to });
    return out;
  };
  const posAfter = (m: string) => {
    const i = view.state.doc.toString().indexOf(m);
    if (i < 0) throw new Error("marker not found: " + m);
    return i + m.length;
  };
  let loaded: { from: number; to: number }[] = [];
  const inputAccess = new Compartment();
  /** 源码 / 预览开关:同一个 `EditorView`,只换装饰插件,撤销栈与选区都不动。 */
  const livePreviewCompartment = new Compartment();
  return {
    name: "codemirror6-live-preview",
    rust,
    mount(el) {
      view = new EditorView({
        parent: el,
        state: EditorState.create({
          doc: "",
          extensions: [
            history(),
            inputAccess.of([EditorView.editable.of(true), EditorState.readOnly.of(false)]),
            // Cmd/Ctrl-Z, Shift-Cmd-Z, Cmd-Y: without this keymap the shortcuts do nothing (the undo COMMAND works,
            // the key was never bound — found by hand-testing the Agent-patch undo).
            keymap.of(historyKeymap),
            markdown({ base: markdownLanguage, extensions: [Footnote] }),
            EditorView.lineWrapping,
            livePreviewCompartment.of(viewState.source ? [] : livePreview),
            theme,
            EditorView.updateListener.of((u) => {
              if (u.docChanged && !u.transactions.some((t) => t.annotation(fromRust))) sync.local(u.changes);
              // Keep the outline's "current section" in step with the caret and the text.
              if (u.docChanged || u.selectionSet) renderOutline();
            }),
          ],
        }),
      });
      // not inside an update (this is called from the update listener): rebuild the live preview right after it
      bindHostShortcuts(view, post);
      let wasComposing = false;
      view.contentDOM.addEventListener("compositionstart", () => { wasComposing = true; eventLog("compositionstart"); });
      view.contentDOM.addEventListener("compositionend", () => {
        wasComposing = false; eventLog("compositionend");
        setTimeout(() => {
          // A source switch asked for mid-composition waits for the composition to end (no lost characters).
          const pending = pendingSource;
          pendingSource = null;
          if (pending !== null) setSourceMode(pending);
          sync.compositionEnded();
        }, 0);
      });
      // composition that stops without a compositionend event = something interrupted it
      setInterval(() => { if (wasComposing && !view.composing) { wasComposing = false; eventLog("COMPOSITION INTERRUPTED (view stopped composing without compositionend)"); } }, 100);
      sync = new RustSync(
        post,
        () => queueMicrotask(() => { view.dispatch({ effects: refresh.of(null) }); renderOutline(); }),
        // The Agent's change goes into the author's undo history like any edit: one Ctrl-Z takes it back.
        (changes) => {
          const during = view.composing;
          const caret = view.state.selection.main.head;
          view.dispatch({ changes, annotations: [fromRust.of(true), Transaction.userEvent.of("agent")] });
          eventLog(`Agent patch applied${during ? " WHILE COMPOSING" : ""} (caret ${caret}→${view.state.selection.main.head}, composing now: ${view.composing})`);
        },
        // Rust's answer to `ready`: put its text into the editor without echoing it back, then adopt its blocks.
        (m) => {
          sync.loading = true;
          view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: m.text }, selection: { anchor: 0 } });
          sync.loading = false;
          rustTops = () => (sync.active ? sync.blocks : null);
          sync.adopt(m);
        },
        {
          getText: () => view.state.doc.toString(),
          isComposing: () => view.composing,
          onView: (source, outline) => applyView(source, outline),
          onInputLock: (locked) => view.dispatch({ effects: inputAccess.reconfigure([EditorView.editable.of(!locked), EditorState.readOnly.of(locked)]) }),
          computeHash: window.__DIGGER__?.mode === "selftest",
          onState: (state) => {
            if (state === "conflict" && sync.conflictInfo) {
              showConflict({ kind: "conflict", snapshotText: sync.conflictInfo.snapshot.text, draft: sync.conflictInfo.draft });
            } else if (state === "failed" && sync.failureInfo) {
              showConflict({ kind: "failed", snapshotText: "", draft: sync.failureInfo.draft, message: sync.failureInfo.message, retryable: sync.failureInfo.retryable });
            } else {
              showConflict(null);
            }
          },
        },
      );
    },
    load(md) {
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: md }, selection: { anchor: 0 } });
      // Make sure the parser has finished before blocks are read (large documents parse incrementally).
      syntaxTree(view.state);
      loaded = blocks(view.state);
    },
    getMarkdown: () => view.state.doc.toString(),
    blockRanges: () => loaded,
    blockKinds() {
      syntaxTree(view.state);
      const out: { name: string; startLine: number; endLine: number }[] = [];
      const doc = view.state.doc;
      for (let n = syntaxTree(view.state).topNode.firstChild; n; n = n.nextSibling) {
        const end = n.from + doc.sliceString(n.from, n.to).trimEnd().length;
        out.push({ name: n.name, startLine: doc.lineAt(n.from).number - 1, endLine: doc.lineAt(Math.max(n.from, end - 1)).number - 1 });
      }
      return out;
    },
    insertAfter(m, text) { view.dispatch({ changes: { from: posAfter(m), insert: text } }); },
    caretAfter(m) { view.dispatch({ selection: { anchor: posAfter(m) } }); },
    caretAtStart() { view.dispatch({ selection: { anchor: 0 } }); },
    visibleTextOf(m) {
      const pos = posAfter(m) - 1;
      const b = blocks(view.state).find((x) => pos >= x.from && pos <= x.to)!;
      const lines: string[] = [];
      view.contentDOM.querySelectorAll<HTMLElement>(".cm-line").forEach((el) => {
        const p = view.posAtDOM(el);
        if (p >= b.from && p <= b.to) lines.push(el.innerText);
      });
      return lines.join("\n");
    },
    // CodeMirror inserts <img class="cm-widgetBuffer"> spacers around widgets; they are not content.
    imgCount: () => view.contentDOM.querySelectorAll("img:not(.cm-widgetBuffer)").length,
    moveBlock(from, to) {
      const bs = blocks(view.state);
      const gapEnd = (i: number) => (i + 1 < bs.length ? bs[i + 1].from : view.state.doc.length);
      const unit = { from: bs[from].from, to: gapEnd(from) };
      const text = view.state.doc.sliceString(unit.from, unit.to);
      const at = to < bs.length ? bs[to].from : view.state.doc.length;
      view.dispatch({ changes: [{ from: unit.from, to: unit.to }, { from: at, insert: text }] });
    },
    typeChar(ch) { view.dispatch(view.state.replaceSelection(ch)); },
    sourceOffsetOfCaret: () => view.state.selection.main.head,
  };
}
