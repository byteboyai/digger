// The heading outline for the open document: entries come from the block list Rust already owns
// (no full-text scan on every keystroke), and the text is the heading with inline Markdown removed.
import { GFM, parser } from "@lezer/markdown";
import type { RBlock } from "./rust-sync.js";

export interface OutlineEntry {
  /** UTF-16 offset of the heading block in the editor document */
  from: number;
  level: number;
  /** heading text without inline markers; `（无标题）` when the heading is empty */
  text: string;
}

export const UNTITLED = "（无标题）";

/** The same dialect the editor highlights with (GFM adds strikethrough). */
const inline = parser.configure(GFM);
/** Syntax that a rendered heading does not show. */
const HIDDEN = new Set(["HeaderMark", "EmphasisMark", "StrikethroughMark", "CodeMark"]);

/**
 * The heading as a reader sees it. A real Markdown parse decides what is syntax: `2 * 3`, the inside of a code
 * span and `snake_case` stay as typed. The title is parsed as heading content so `1.` or `-` never start a list.
 */
function stripInline(source: string): string {
  const text = `# ${source}`;
  const cuts: { from: number; to: number }[] = [];
  const cut = (from: number, to: number) => { cuts.push({ from, to }); };
  inline.parse(text).iterate({
    enter(node) {
      if (HIDDEN.has(node.name)) return cut(node.from, node.to);
      if (node.name === "Escape") return cut(node.from, node.from + 1);
      if (node.name === "Link" || node.name === "Image") {
        const marks = node.node.getChildren("LinkMark");
        // Without a destination or a label `[text]` is ordinary text.
        const target = node.node.getChild("URL") ?? node.node.getChild("LinkLabel");
        if (!target || marks.length < 2) return;
        cut(node.from, marks[0].to);
        cut(marks[1].from, node.to);
      }
    },
  });
  let out = "";
  let at = 0;
  for (const { from, to } of cuts.sort((a, b) => a.from - b.from)) {
    if (from > at) out += text.slice(at, from);
    at = Math.max(at, to);
  }
  return (out + text.slice(at)).replace(/\s+/g, " ").trim();
}

/** One heading's display text: inline markers removed, empty headings named. */
export function outlineText(title: string | null | undefined): string {
  const text = stripInline(title ?? "");
  return text === "" ? UNTITLED : text;
}

/** Top-level headings in document order. Quotes and lists are not headings, so a `#` inside them never shows up. */
export function outlineEntries(blocks: RBlock[]): OutlineEntry[] {
  return blocks
    .filter((block) => block.level !== null)
    .map((block) => ({
      from: block.from,
      level: block.level as number,
      text: outlineText(block.title),
    }));
}

/** Index of the heading whose section holds `pos`; `-1` before the first heading. */
export function currentEntry(entries: OutlineEntry[], pos: number): number {
  let found = -1;
  for (let index = 0; index < entries.length; index++) {
    if (entries[index].from > pos) break;
    found = index;
  }
  return found;
}
