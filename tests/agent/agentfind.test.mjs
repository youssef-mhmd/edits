// node --test tests/agent/agentfind.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { itemText, normText, pickByText } from "../../ui/src/agentfind.ts";

const paras = [
  { id: "0.1", text: "Quarterly  Report" },
  { id: "0.2", text: "The report covers the quarter." },
  { id: "0.3", text: "Summary" },
  { id: "0.4", text: "summary" },
];
const pick = (find, occ) =>
  pickByText(paras, (p) => p.text, (p) => p.id, find, "paragraph", occ).id;

test("text is compared without case and extra spaces", () => {
  assert.equal(normText("  A\n b  C "), "a b c");
  assert.equal(pick("quarterly report"), "0.1");
  assert.equal(pick("covers"), "0.2");
});

test("an exact match wins over ones that contain it", () => {
  // "report" is in 0.1 and 0.2, and neither is exactly it.
  assert.throws(() => pick("report"), /2 paragraphs have "report": 0.1 "Quarterly Report", 0.2/);
  assert.equal(pick("report", 2), "0.2");
  // "Summary" is exactly two paragraphs (case aside): still ambiguous.
  assert.throws(() => pick("Summary"), /2 paragraphs/);
  assert.equal(pick("Quarterly Report"), "0.1");
});

test("nothing found, and bad occurrences, say so", () => {
  assert.throws(() => pick("zzz"), /no paragraph has the text "zzz"/);
  assert.throws(() => pick("report", 3), /`occurrence` 3: 2 paragraph/);
  assert.throws(() => pick("  "), /empty/);
});

test("items: text boxes and tables have text, others none", () => {
  assert.equal(itemText({ type: "text", text: "Hi" }), "Hi");
  assert.equal(itemText({ type: "table", cells: [["a", "b"], ["c", "d"]] }), "a b c d");
  assert.equal(itemText({ type: "shape" }), "");
});

test("Arabic text is found", () => {
  const list = [{ id: 1, text: "مرحبا بالعالم" }, { id: 2, text: "نص آخر" }];
  assert.equal(pickByText(list, (x) => x.text, (x) => x.id, "بالعالم", "item").id, 1);
});
