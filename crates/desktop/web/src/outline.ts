// The heading outline for the open document: entries come from the block list Rust already owns
// (no full-text scan on every keystroke), and the text is the heading with inline Markdown removed.
import type { RBlock } from "./rust-sync.js";

export interface OutlineEntry {
  /** UTF-16 offset of the heading block in the editor document */
  from: number;
  level: number;
  /** heading text without inline markers; `（无标题）` when the heading is empty */
  text: string;
}

export const UNTITLED = "（无标题）";

/** Code spans and emphasis runs, stripped so the outline reads like a table of contents. */
const CODE = /`+([^`]*)`+/g;
const EMPHASIS = /(\*\*\*|\*\*|\*|___|__|_)([^\n]+?)\1/g;

function stripInline(source: string): string {
  return source
    // images first: `![alt](url)` keeps the alt text, `[text](url)` keeps the text
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]*)\]\[[^\]]*\]/g, "$1")
    .replace(CODE, "$1")
    .replace(
      EMPHASIS,
      (whole: string, mark: string, body: string, offset: number, all: string) => {
        // CommonMark: `_` inside a word is not emphasis (`snake_case` stays as typed).
        if (mark.includes("_")) {
          const before = offset > 0 ? all[offset - 1] : "";
          const after = all[offset + whole.length] ?? "";
          if (/\w/.test(before) || /\w/.test(after)) return whole;
        }
        return body;
      },
    )
    .replace(/\s+/g, " ")
    .trim();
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
