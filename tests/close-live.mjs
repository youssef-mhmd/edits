// A paragraph open for typing when the window closes (tests/close.ps1).
// usage: node close-live.mjs PORT open|typed   opens one live (and types into it)
//        node close-live.mjs PORT answer       waits for the save prompt, then discards
const [port, mode] = process.argv.slice(2);
const t = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((x) => x.type === "page");
const ws = new WebSocket(t.webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0;
const send = (method, params) =>
  new Promise((resolve) => {
    const n = ++id;
    ws.addEventListener("message", function on(m) {
      const msg = JSON.parse(m.data);
      if (msg.id === n) {
        ws.removeEventListener("message", on);
        resolve(msg.result);
      }
    });
    ws.send(JSON.stringify({ id: n, method, params }));
  });
const evaluate = async (expression) =>
  (await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }))?.result?.value;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

if (mode === "answer") {
  // The prompt must come soon: the close handler waits a short while at most.
  const t0 = Date.now();
  let shown = false;
  while (Date.now() - t0 < 3000) {
    shown = await evaluate("!!document.querySelector('[role=alertdialog]')").catch(() => false);
    if (shown) break;
    await sleep(25);
  }
  console.log(`  save prompt: ${shown ? `shown after ${Date.now() - t0} ms` : "never shown"}`);
  if (shown) {
    await evaluate(
      "(() => { const d = document.querySelector('[role=alertdialog]'); [...d.querySelectorAll('button')][1].click(); return 1; })()",
    );
  }
  process.exit(shown ? 0 : 1);
}

await evaluate(
  "(async () => { const v = __viewer; v.fitWidth(); v.goToPage(0); [...document.querySelectorAll('header button')].find(b => b.getAttribute('aria-label') === 'Edit text on the page: point at a paragraph and click' || b.title === 'Edit text on the page: point at a paragraph and click').click(); const p = await v.textEdits.paragraphs(0); window.__p = p.find(q => !q.refused && !q.mixed && q.lines.length >= 2); return 1; })()",
);
await sleep(1500);
const [x, y] = await evaluate(
  "(() => { const v = __viewer; const box = v.boxes.get(0); const s = v.scroller.getBoundingClientRect(); const r = __p.lines[0].rect; const fx = (r[0] + r[2]) / 2, fy = (r[1] + r[3]) / 2; return [s.left + box.x + fx * box.pw / v.dpr - v.scroller.scrollLeft, s.top + box.y + fy * box.ph / v.dpr - v.scroller.scrollTop]; })()",
);
await send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
await send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
await sleep(800);
if (mode === "typed") {
  await evaluate(
    "(() => { const a = document.querySelector('.tedit'); a.value += 'xyz'; a.dispatchEvent(new Event('input')); })()",
  );
  await sleep(300);
}
console.log(
  "  open at close: " +
    (await evaluate("[!!document.querySelector('.tedit.live'), !!document.querySelector('.tsnip'), __viewer.textEdits.busy]")),
);
process.exit(0);
