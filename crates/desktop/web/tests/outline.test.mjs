// Pure tests for the heading outline: no DOM, no CodeMirror. The block list is what Rust sends.
import { test } from "node:test";
import assert from "node:assert/strict";
import { UNTITLED, currentEntry, outlineEntries, outlineText } from "../.test-dist/src/outline.js";

function block(from, to, level = null, title = null, kind = "paragraph") {
  return { id: `b${from}`, kind, level, title, how: "Exact", from, to, head: "" };
}

test("only blocks that carry a heading level become entries", () => {
  const blocks = [
    block(0, 8, 1, "第一章", "heading"),
    block(9, 20, null, null, "paragraph"),
    block(21, 30, 3, "小节", "heading"),
    block(31, 40, null, "引用里的标题", "quote"),
  ];
  assert.deepEqual(outlineEntries(blocks), [
    { from: 0, level: 1, text: "第一章" },
    { from: 21, level: 3, text: "小节" },
  ]);
});

test("inline markers are stripped from the outline text", () => {
  assert.equal(outlineText("**a** `b` [c](u) _d_"), "a b c d");
  assert.equal(outlineText("![图](image.png) 图注"), "图 图注");
  assert.equal(outlineText("[引用式][ref] 结尾"), "引用式 结尾");
});

test("underscores inside a word are not emphasis", () => {
  assert.equal(outlineText("snake_case"), "snake_case");
  assert.equal(outlineText("a_b_c and _real_"), "a_b_c and real");
});

test("an empty heading is named, not blank", () => {
  assert.equal(outlineText(""), UNTITLED);
  assert.equal(outlineText(null), UNTITLED);
  assert.equal(outlineText("   "), UNTITLED);
});

test("the current section is the last heading at or before the caret", () => {
  const entries = outlineEntries([
    block(10, 20, 1, "甲", "heading"),
    block(20, 40, 2, "乙", "heading"),
    block(40, 60, 2, "丙", "heading"),
  ]);
  assert.deepEqual(
    entries.map((entry) => entry.from),
    [10, 20, 40],
  );
  assert.equal(currentEntry(entries, 0), -1, "before the first heading there is no section");
  assert.equal(currentEntry(entries, 9), -1);
  assert.equal(currentEntry(entries, 10), 0, "the heading line belongs to its own section");
  assert.equal(currentEntry(entries, 25), 1);
  assert.equal(currentEntry(entries, 999), 2);
  assert.equal(currentEntry([], 5), -1);
});

test("the outline never reads the text itself", () => {
  // The signature takes blocks only: a long document costs nothing beyond the list Rust already parsed,
  // so an entry can be built from a block without the surrounding text.
  const entries = outlineEntries([block(0, 8, 2, "标题", "heading")]);
  assert.deepEqual(entries, [{ from: 0, level: 2, text: "标题" }]);
});

test("only real Markdown markers are removed", () => {
  assert.equal(outlineText("2 * 3 * 4"), "2 * 3 * 4");
  assert.equal(outlineText("src/**/*.rs 匹配"), "src/**/*.rs 匹配");
  assert.equal(outlineText("`__init__` 方法"), "__init__ 方法");
  assert.equal(outlineText("`a*b*c`"), "a*b*c");
  assert.equal(outlineText("a \\* b"), "a * b");
  assert.equal(outlineText("** **"), "** **");
  assert.equal(outlineText("[待定] 事项"), "[待定] 事项");
  assert.equal(outlineText("***重点*** 和 ~~删掉~~"), "重点 和 删掉");
});

test("text that looks like block syntax stays text", () => {
  assert.equal(outlineText("1. 开端"), "1. 开端");
  assert.equal(outlineText("- 尾声 -"), "- 尾声 -");
  assert.equal(outlineText("学习 C#"), "学习 C#");
});
