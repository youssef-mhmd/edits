// node --test tests/agent/modals.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { anyOpen, dialogOpen, modal, registerModal } from "../../ui/src/modals.ts";

test("modals nest, and each ends once", () => {
  assert.equal(anyOpen(), false);
  const a = registerModal();
  const b = modal(null, "dialog");
  assert.ok(anyOpen() && dialogOpen());
  a();
  a();
  assert.ok(dialogOpen(), "the second is still open");
  b.destroy();
  assert.equal(anyOpen(), false);
  const p = registerModal("palette");
  assert.ok(anyOpen() && !dialogOpen());
  p();
  assert.equal(anyOpen(), false);
});
