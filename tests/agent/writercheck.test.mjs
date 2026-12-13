// node --test tests/agent/writercheck.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { checkDoc, markNames, nodeNames, unknownMessage } from "../../ui/src/writer/check.ts";
import { schema } from "../../ui/src/writer/schema.ts";

test("the names agents may use are listed with their attributes", () => {
  assert.ok(nodeNames(schema).includes("heading (level, align, dir)"));
  assert.ok(nodeNames(schema).some((n) => n.startsWith("table_cell")));
  assert.ok(nodeNames(schema).includes("hard_break"));
  assert.ok(markNames(schema).includes("strong"));
  assert.ok(markNames(schema).includes("font (family)"));
});

test("wrong names are found, with the right ones in the message", () => {
  const doc = {
    type: "doc",
    content: [
      { type: "code_block", content: [{ type: "text", text: "x" }] },
      { type: "paragraph", content: [{ type: "text", text: "y", marks: [{ type: "bold" }, { type: "strong" }] }] },
    ],
  };
  const c = checkDoc(schema, doc);
  assert.deepEqual(c.unknown, ['node "code_block"', 'mark "bold"']);
  const m = unknownMessage(schema, c.unknown);
  assert.ok(m.includes('node "code_block"') && m.includes("Marks: strong") && m.includes("hard_break"), m);
});

test("attributes the editor drops are named", () => {
  const doc = {
    type: "doc",
    content: [
      {
        type: "table",
        content: [
          {
            type: "table_row",
            content: [
              {
                type: "table_cell",
                attrs: { background: "#eee", colspan: 1 },
                content: [{ type: "paragraph", content: [{ type: "text", text: "a", marks: [{ type: "font", attrs: { family: "Consolas", weight: 7 } }] }] }],
              },
            ],
          },
        ],
      },
    ],
  };
  const c = checkDoc(schema, doc);
  assert.deepEqual(c.unknown, []);
  assert.deepEqual(c.ignored, ["table_cell.background", "mark font.weight"]);
});
