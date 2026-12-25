// Drives the edits app through WebView2's DevTools protocol.
// usage: node scripts/ui-drive.mjs <pdf or ""> <steps.json> <screenshot dir>
// Needs a release build (npx tauri build --no-bundle). The viewer is on window.__viewer.
// steps: [{eval: "js"}, {key: "PageDown", ctrl?, shift?, code?, text?}, {click: "css selector"},
//         {select: ["css", "value"]}, {wait: ms}, {shot: "name"}, {log: "js expr", expect?: value}]
//        {relaunch: true}: ends the app as a crash would and starts it again on the same file and state folder.
//        {mcp: [requests]}: an agent (`edits.exe --mcp`, started on first use) sends JSON-RPC requests;
//        {mcpClose: true} ends it; {mcpLog: true, expect?: "text"} prints its replies (and checks one holds the text).
// A failed `expect` ends the run with exit code 1.
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { resolve } from "node:path";

const [pdf, stepsFile, outDir] = process.argv.slice(2);
const steps = JSON.parse(readFileSync(stepsFile, "utf8"));
const port = 9333;
const exe = fileURLToPath(new URL("../target/release/edits.exe", import.meta.url));
// A fresh state folder per run (no remembered positions), unless one is given.
const stateDir = process.env.EDITS_STATE_DIR ?? mkdtempSync(`${tmpdir()}/edits-ui-test-`);
// Its own agent pipe: never the user's app's.
const agentPipe = `edits-agent-ui-${process.pid}`;
const appEnv = {
  ...process.env,
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  // Never hand off to, or save into, the user's own running app.
  // UI_SINGLE_INSTANCE=1 keeps it on, to test second launches ({"launch": FILE} steps).
  ...(process.env.UI_SINGLE_INSTANCE ? {} : { EDITS_NO_SINGLE_INSTANCE: "1" }),
  EDITS_STATE_DIR: stateDir,
  EDITS_AGENT_PIPE: agentPipe,
  // Its own WebView2 browser: with the user's edits open, a shared one
  // would ignore the debugging port.
  WEBVIEW2_USER_DATA_FOLDER: `${stateDir}/webview`,
};
const launchApp = () => spawn(exe, pdf ? pdf.split("|") : [], { env: appEnv, stdio: "ignore" });
let app = launchApp();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let ws;
let id = 0;
const pending = new Map();
/** Connects to the app's page, skipping `stale` (a page of an app ended before). */
const connect = async (stale) => {
  let target;
  for (let i = 0; i < 100 && !target; i++) {
    await sleep(100);
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      target = list.find((t) => t.type === "page" && t.id !== stale);
    } catch {}
  }
  if (!target) throw new Error("no debug target");
  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.id && pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    }
  };
  return target.id;
};
let pageId = await connect();
const send = (method, params = {}) =>
  new Promise((r) => {
    const n = ++id;
    pending.set(n, r);
    ws.send(JSON.stringify({ id: n, method, params }));
  });
const evaluate = async (expression) => {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails));
  return r.result?.result?.value;
};

const repoDir = fileURLToPath(new URL("..", import.meta.url))
  .replace(/[\\/]$/, "")
  .replaceAll("\\", "/");
const started = async () => {
  await sleep(1500);
  // Scenarios that write files put them in the output folder.
  await evaluate(`window.__out = ${JSON.stringify(resolve(outDir).replaceAll("\\", "/"))}`);
  // The file opened, for scenarios that open a file beside it.
  if (pdf) await evaluate(`window.__file = ${JSON.stringify(resolve(pdf))}`);
  // The repository, for scenarios that read tracked fixtures (brand pictures, tests/).
  await evaluate(`window.__repo = ${JSON.stringify(repoDir)}`);
};
await started();
let mcp = null;
const mcpOut = [];
let failed = false;
const check = (what, ok, got) => {
  if (ok) return;
  console.log(`FAIL ${what}: got ${JSON.stringify(got)}`);
  failed = true;
};
for (const s of steps) {
  if (s.relaunch) {
    // As a crash: no close handler runs, so unsaved work stays in its recovery file.
    ws.close();
    const gone = new Promise((r) => app.once("exit", r));
    app.kill();
    await gone;
    // Until its WebView2 browser has gone too (it holds the debugging port).
    for (let i = 0; i < 100; i++) {
      try {
        await fetch(`http://127.0.0.1:${port}/json`);
        await sleep(100);
      } catch {
        break;
      }
    }
    app = launchApp();
    pageId = await connect(pageId);
    await started();
  }
  if (s.mcp) {
    if (!mcp) {
      mcp = spawn(exe, ["--mcp"], { env: { ...process.env, EDITS_AGENT_PIPE: agentPipe } });
      let buf = "";
      mcp.stdout.on("data", (d) => {
        buf += d;
        for (let i; (i = buf.indexOf("\n")) >= 0; buf = buf.slice(i + 1)) mcpOut.push(buf.slice(0, i));
      });
    }
    for (const r of s.mcp) mcp.stdin.write(JSON.stringify(r) + "\n");
  }
  if (s.mcpClose && mcp) {
    mcp.stdin.end();
    mcp = null;
  }
  if (s.eval) await evaluate(s.eval);
  if (s.click) await evaluate(`document.querySelector(${JSON.stringify(s.click)}).click()`);
  if (s.select)
    await evaluate(`(() => { const el = document.querySelector(${JSON.stringify(s.select[0])});
      el.value = ${JSON.stringify(s.select[1])}; el.dispatchEvent(new Event('change', {bubbles: true})); })()`);
  if (s.key) {
    const mods = (s.alt ? 1 : 0) | (s.ctrl ? 2 : 0) | (s.shift ? 8 : 0);
    const base = { key: s.key, code: s.code ?? s.key, modifiers: mods, windowsVirtualKeyCode: s.vk ?? 0 };
    // `text` types that character too (a key with no text only presses).
    await send("Input.dispatchKeyEvent", { type: "keyDown", ...base, ...(s.text ? { text: s.text } : {}) });
    await send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
  }
  if (s.launch) {
    // A second launch, as a double-click in Explorer would do.
    const second = spawn(exe, [s.launch], {
      env: { ...process.env, EDITS_STATE_DIR: stateDir },
      stdio: "ignore",
    });
    await new Promise((r) => second.on("exit", r));
  }
  if (s.move) {
    const [x, y] = await evaluate(s.move);
    await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
  }
  if (s.tap) {
    const [x, y] = await evaluate(s.tap);
    const mods = (s.alt ? 1 : 0) | (s.ctrl ? 2 : 0) | (s.shift ? 8 : 0);
    await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y, modifiers: mods });
    for (const type of ["mousePressed", "mouseReleased"])
      await send("Input.dispatchMouseEvent", {
        type,
        x,
        y,
        button: "left",
        buttons: type === "mousePressed" ? 1 : 0,
        clickCount: 1,
        modifiers: mods,
      });
  }
  if (s.drag || s.dblclick) {
    // Expression giving [x1, y1, x2, y2] (drag) or [x, y] (double-click) in window pixels.
    const pts = await evaluate(s.drag ?? s.dblclick);
    const mouse = (type, x, y, extra = {}) =>
      send("Input.dispatchMouseEvent", {
        type,
        x,
        y,
        button: "left",
        buttons: type === "mouseReleased" ? 0 : 1,
        modifiers: (s.alt ? 1 : 0) | (s.ctrl ? 2 : 0) | (s.shift ? 8 : 0),
        ...extra,
      });
    if (s.drag) {
      const [x1, y1, x2, y2] = pts;
      await mouse("mousePressed", x1, y1, { clickCount: 1 });
      for (let k = 1; k <= 8; k++)
        await mouse("mouseMoved", x1 + ((x2 - x1) * k) / 8, y1 + ((y2 - y1) * k) / 8);
      await mouse("mouseReleased", x2, y2, { clickCount: 1 });
    } else {
      const [x, y] = pts;
      await mouse("mousePressed", x, y, { clickCount: 1 });
      await mouse("mouseReleased", x, y, { clickCount: 1 });
      await mouse("mousePressed", x, y, { clickCount: 2 });
      await mouse("mouseReleased", x, y, { clickCount: 2 });
    }
  }
  if (s.wait) await sleep(s.wait);
  if (s.log) {
    const got = await evaluate(s.log);
    console.log(s.log, "=>", JSON.stringify(got));
    if ("expect" in s) check(s.log, JSON.stringify(got) === JSON.stringify(s.expect), got);
  }
  if (s.mcpLog) {
    console.log("agent replies =>", mcpOut.join("\n"));
    if (s.expect)
      check(
        `agent replies hold ${s.expect}`,
        mcpOut.some((l) => l.includes(s.expect)),
        mcpOut,
      );
  }
  if (s.shot) {
    const r = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(`${outDir}/${s.shot}.png`, Buffer.from(r.result.data, "base64"));
  }
}
ws.close();
if (mcp) mcp.kill();
app.kill();
process.exit(failed ? 1 : 0);
