// node --test tests/agent/agentgeom.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  centered,
  layoutToPoints,
  marginSpan,
  pageSizes,
  rectToFractions,
  rectToPoints,
  toFractions,
  toPoints,
} from "../../ui/src/agentgeom.ts";

const letter = { w: 612, h: 792 };
const turned = { w: 792, h: 612 }; // a /Rotate 90 page: sizes come with rotation applied

test("points to fractions scale by the page as shown", () => {
  assert.deepEqual(toFractions(letter, [[0, 0], [612, 792], [306, 396]]), [[0, 0], [1, 1], [0.5, 0.5]]);
  assert.deepEqual(toFractions(turned, [[792, 0]]), [[1, 0]]);
});

test("round trip", () => {
  const pts = [[12.5, 700], [600, 3]];
  for (const p of [letter, turned]) {
    const back = toPoints(p, toFractions(p, pts));
    back.forEach((q, i) => q.forEach((v, j) => assert.ok(Math.abs(v - pts[i][j]) < 1e-9)));
  }
});

test("rects are normalised", () => {
  assert.deepEqual(rectToFractions(letter, [0, 0, 612, 792]), [0, 0, 1, 1]);
  assert.deepEqual(rectToFractions(letter, [612, 792, 0, 0]), [0, 0, 1, 1]);
  assert.deepEqual(rectToPoints(letter, [0.5, 0.5, 0, 0]), [0, 0, 306, 396]);
});

test("bad input throws a message naming the problem", () => {
  assert.throws(() => rectToFractions(letter, [0, 0, 1]), /4 numbers/);
  assert.throws(() => toFractions(letter, [[0, Number.NaN]]), /number/);
});

test("open's page sizes: the first, and runs when they vary", () => {
  assert.deepEqual(pageSizes([letter, letter]), { page_size: { width: 612, height: 792 }, sizes_vary: false });
  assert.deepEqual(pageSizes([letter, letter, turned, letter]), {
    page_size: { width: 612, height: 792 },
    sizes_vary: true,
    page_sizes: [
      { pages: "1-2", width: 612, height: 792 },
      { pages: "3", width: 792, height: 612 },
      { pages: "4", width: 612, height: 792 },
    ],
  });
  assert.deepEqual(pageSizes([{ w: 595.2756, h: 841.8898 }]), {
    page_size: { width: 595.28, height: 841.89 },
    sizes_vary: false,
  });
  assert.deepEqual(pageSizes([]), { page_size: null, sizes_vary: false });
});

test("layout reports come back in points", () => {
  const d = layoutToPoints(letter, {
    rect: [0.1, 0.5, 0.5, 0.25],
    lines: 2,
    overflow: { height: 4.5 },
    runs_over: [[0, 0, 0.5, 0.5]],
  });
  assert.deepEqual(d, {
    rect: [61.2, 198, 306, 396],
    lines: 2,
    overflow: { height: 4.5 },
    runs_over: [[0, 0, 306, 396]],
  });
  assert.equal("runs_over" in layoutToPoints(letter, { rect: [0, 0, 1, 1] }), false);
});

test("centred on the page and between margins", () => {
  // A 100 pt box at x 72 on a Letter page: centred, its left edge is at 256.
  const r = rectToFractions(letter, [72, 100, 172, 140]);
  const c = rectToPoints(letter, centered(r, [0, 1]));
  assert.ok(Math.abs(c[0] - 256) < 1e-6 && Math.abs(c[2] - 356) < 1e-6, String(c));
  assert.equal(c[1], 100);
  // Margins 50 left and 150 right: the middle is at (50 + 462) / 2 = 256.
  const m = rectToPoints(letter, centered(r, marginSpan(letter, [50, 20, 150, 20], 72)));
  assert.ok(Math.abs((m[0] + m[2]) / 2 - 256) < 1e-6, String(m));
  // No margins: 72 on each side, the page's middle.
  assert.deepEqual(marginSpan(letter, null, 72), [72 / 612, 1 - 72 / 612]);
  // Margins wider than the page: the whole page.
  assert.deepEqual(marginSpan(letter, [400, 0, 400, 0], 72), [0, 1]);
});
