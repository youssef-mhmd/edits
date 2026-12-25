// node --test tests/agent/tabs.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { baseName, can, isWriterFile, nameOf, normalizePath, samePath } from "../../ui/src/tabs.ts";

const CAPS = ["pdfEdit", "pdfDocument", "export", "print", "find", "docxEdit", "writerEdit"];

test("what each kind of tab can do", () => {
  const yes = {
    pdf: ["pdfEdit", "pdfDocument", "export", "print", "find"],
    docx: ["print", "find", "docxEdit"],
    writer: ["writerEdit"],
  };
  for (const [kind, caps] of Object.entries(yes))
    for (const c of CAPS) assert.equal(can({ kind }, c), caps.includes(c), `${kind} ${c}`);
  for (const c of CAPS) {
    assert.equal(can(null, c), false);
    assert.equal(can(undefined, c), false);
  }
});

test("path helpers", () => {
  assert.equal(nameOf("C:\\a\\b\\Report.PDF"), "Report.PDF");
  assert.equal(nameOf("/home/x/y.pdf"), "y.pdf");
  assert.equal(baseName("C:\\a\\Report.PDF"), "Report");
  assert.ok(samePath("C:\\A\\b.pdf", "c:\\a\\B.PDF"));
  assert.equal(normalizePath("C:/a/b.pdf", true), "C:\\a\\b.pdf");
  assert.equal(normalizePath("/a/b.pdf", false), "/a/b.pdf");
  assert.ok(isWriterFile("x.EDOC") && !isWriterFile("x.pdf"));
});
