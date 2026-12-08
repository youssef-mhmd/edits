// Drives edits as an AI agent would: over MCP through `edits.exe --mcp`.
// usage: node scripts/agent-drive.mjs <scenario.json> <out dir>
// Needs a release build (npx tauri build --no-bundle). The agent's folder is a
// fresh folder inside the output folder (`${out}`); `${repo}` is the repository, `${out}` the output folder and
// `${name.key}` a value saved by an earlier step.
//
// steps:
//   {call: "tool", args: {...}, expect: {ok?: bool, error?: "text", json?: {...subset}, image?: {maxWidth}},
//    (in json: {$length: n}, {$min: n}, {$max: n}, {$contains: "text"}, {$lacks: "text"} test the value there)
//    save?: "name", progress?: n (at least n progress notifications), shot?: "file" (page_image saved)}
//   {ui: {eval | click | log: "js"}}   acts on the window over DevTools
//   {wait: ms}
//   {launch: true}   restart the app (the bridge must reconnect)
//   {kill: true}     end the app
//   {reconnect: true} end the bridge (the agent disconnects) and start a new one
//   {copy: [src, dst]} copy a file (dst relative to the output folder)
//   {file: path, contains?: "text"} a file (relative to the output folder) exists and holds the text
//   {assert: "js expression", label?: "text"} true over the saved values (`saved.name...`, `same(a, b)` for deep equality)
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [scenarioFile, outArg] = process.argv.slice(2);
if (!scenarioFile || !outArg) {
  console.error("usage: node scripts/agent-drive.mjs <scenario.json> <out dir>");
  process.exit(2);
}
const steps = JSON.parse(readFileSync(scenarioFile, "utf8"));
const logDir = resolve(outArg);
mkdirSync(logDir, { recursive: true });
// A fresh folder per run, so files from an earlier run never get in the way.
const out = mkdtempSync(`${logDir}/work-`);
const repo = fileURLToPath(new URL("..", import.meta.url)).replace(/[\\/]+$/, "");
const exe = fileURLToPath(new URL("../target/release/edits.exe", import.meta.url));
const port = 9334;
const stateDir = mkdtempSync(`${tmpdir()}/edits-agent-test-`);
const env = {
  ...process.env,
  EDITS_AGENT_PIPE: `edits-agent-test-${process.pid}`,
  EDITS_NO_SINGLE_INSTANCE: "1",
  EDITS_STATE_DIR: stateDir,
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  WEBVIEW2_USER_DATA_FOLDER: `${stateDir}/webview`,
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = [];
const say = (...a) => {
  const line = a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" ");
  log.push(line);
  console.log(line);
};

// ---- the app and its window (DevTools) ----
let app = null;
let ws = null;
let cdpId = 0;
const cdpPending = new Map();
async function launch() {
  app = spawn(exe, [], { env, stdio: "ignore" });
  let target;
  for (let i = 0; i < 150 && !target; i++) {
    await sleep(100);
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      target = list.find((t) => t.type === "page");
    } catch {
      // not up yet
    }
  }
  if (!target) throw new Error("no debug target");
  ws = new WebSocket(target.webSocketDebuggerUrl);
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.id && cdpPending.has(msg.id)) {
      cdpPending.get(msg.id)(msg);
      cdpPending.delete(msg.id);
    }
  };
  await new Promise((r) => (ws.onopen = r));
}
function kill() {
  ws?.close();
  ws = null;
  app?.kill();
  app = null;
}
const cdp = (method, params = {}) =>
  new Promise((r) => {
    const n = ++cdpId;
    cdpPending.set(n, r);
    ws.send(JSON.stringify({ id: n, method, params }));
  });
async function evaluate(expression) {
  const r = await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails));
  return r.result?.result?.value;
}

// ---- the agent's side: the bridge over stdio ----
// The agent works in the output folder: relative paths in calls are from there.
let bridge;
let buf = "";
let rpcId = 0;
const rpcPending = new Map();
const progress = new Map();
function startBridge() {
  bridge = spawn(exe, ["--mcp"], { env, cwd: out, stdio: ["pipe", "pipe", "pipe"] });
  buf = "";
  bridge.stdout.setEncoding("utf8");
  bridge.stdout.on("data", (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf("\n")) >= 0) {
      const line = buf.slice(0, i);
      buf = buf.slice(i + 1);
      if (!line.trim()) continue;
      const msg = JSON.parse(line);
      if (msg.method === "notifications/progress") {
        const t = msg.params.progressToken;
        progress.set(t, (progress.get(t) ?? 0) + 1);
      } else if (rpcPending.has(msg.id)) {
        rpcPending.get(msg.id)(msg);
        rpcPending.delete(msg.id);
      }
    }
  });
  bridge.stderr.setEncoding("utf8");
  bridge.stderr.on("data", (d) => say("[bridge]", d.trim()));
}
async function hello() {
  const init = await rpc("initialize", {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: "agent-drive", version: "1" },
  });
  if (!init.result) throw new Error(`initialize: ${JSON.stringify(init)}`);
  bridge.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
}
startBridge();
function rpc(method, params, timeoutMs = 120000) {
  const id = ++rpcId;
  return new Promise((res, rej) => {
    const timer = setTimeout(() => rej(new Error(`${method} timed out`)), timeoutMs);
    rpcPending.set(id, (m) => {
      clearTimeout(timer);
      res(m);
    });
    bridge.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
}

// ---- values ----
const saved = {};
function fill(v) {
  if (typeof v === "string")
    return v.replace(/\$\{([\w.]+)\}/g, (_, k) => {
      if (k === "out") return out.replaceAll("\\", "/");
      if (k === "repo") return repo.replaceAll("\\", "/");
      const val = k.split(".").reduce((o, p) => o?.[p], saved);
      if (val === undefined) throw new Error(`no saved value ${k}`);
      return String(val);
    });
  if (Array.isArray(v)) return v.map(fill);
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fill(x)]));
  return v;
}
// "${a.b}" alone in a string becomes the value itself (numbers stay numbers).
function fillTyped(v) {
  if (typeof v === "string") {
    const m = /^\$\{([\w.]+)\}$/.exec(v);
    if (m && m[1] !== "out" && m[1] !== "repo") return m[1].split(".").reduce((o, p) => o?.[p], saved);
    return fill(v);
  }
  if (Array.isArray(v)) return v.map(fillTyped);
  if (v && typeof v === "object")
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fillTyped(x)]));
  return v;
}
function subset(want, got, path = "") {
  if (want === null || typeof want !== "object") {
    if (want !== got)
      throw new Error(`${path || "value"}: want ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
    return;
  }
  const ops = Object.keys(want).every((k) => k.startsWith("$"));
  if (!ops && (got === null || typeof got !== "object"))
    throw new Error(`${path}: want an object, got ${JSON.stringify(got)}`);
  for (const [k, w] of Object.entries(want)) {
    if (k === "$length") {
      if (got.length !== w) throw new Error(`${path}.length: want ${w}, got ${got.length}`);
    } else if (k === "$min") {
      if (!(got >= w)) throw new Error(`${path}: want at least ${w}`);
    } else if (k === "$contains") {
      if (!JSON.stringify(got).includes(w)) throw new Error(`${path}: does not contain ${JSON.stringify(w)}`);
    } else if (k === "$lacks") {
      if (JSON.stringify(got).includes(w)) throw new Error(`${path}: contains ${JSON.stringify(w)}`);
    } else if (k === "$max") {
      if (!(got <= w)) throw new Error(`${path}: want at most ${w}, got ${JSON.stringify(got)}`);
    } else subset(w, got[k], `${path}.${k}`);
  }
}
function pngSize(b64) {
  const b = Buffer.from(b64, "base64");
  return { w: b.readUInt32BE(16), h: b.readUInt32BE(20) };
}

// ---- run ----
let failed = null;
try {
  await launch();
  await hello();
  for (const [n, s] of steps.entries()) {
    const label = `#${n + 1}`;
    if (s.wait) await sleep(s.wait);
    if (s.kill) kill();
    if (s.copy) copyFileSync(resolve(repo, fill(s.copy[0])), resolve(out, fill(s.copy[1])));
    if (s.launch) await launch();
    if (s.reconnect) {
      const gone = new Promise((r) => bridge.once("exit", r));
      bridge.stdin.end();
      await gone;
      startBridge();
      await hello();
      say(label, "reconnected");
    }
    if (s.file) {
      const f = resolve(out, fill(s.file));
      const text = readFileSync(f, "utf8");
      if (s.contains && !text.includes(fill(s.contains)))
        throw new Error(`${label} ${f} does not contain "${s.contains}"`);
      say(label, "file", f, "ok", `${text.length} chars`);
    }
    if (s.assert) {
      const same = (x, y) => JSON.stringify(x) === JSON.stringify(y);
      const ok = new Function("saved", "same", `return (${s.assert});`)(saved, same);
      if (ok !== true) throw new Error(`${label} assert failed: ${s.label ?? s.assert}`);
      say(label, "assert", s.label ?? s.assert, "ok");
    }
    if (s.ui) {
      if (s.ui.eval) await evaluate(fill(s.ui.eval));
      if (s.ui.click) await evaluate(`document.querySelector(${JSON.stringify(s.ui.click)}).click()`);
      if (s.ui.log) say(label, "ui", s.ui.log, "=>", await evaluate(fill(s.ui.log)));
      if (s.ui.wait) await sleep(s.ui.wait);
    }
    if (s.call) {
      const args = fillTyped(s.args ?? {});
      const token = `p${n}`;
      const t0 = Date.now();
      const r = await rpc(
        "tools/call",
        { name: s.call, arguments: args, _meta: { progressToken: token } },
        s.timeout ?? 120000,
      );
      const ms = Date.now() - t0;
      if (r.error) throw new Error(`${label} ${s.call}: rpc error ${JSON.stringify(r.error)}`);
      const res = r.result;
      const item = res.content?.[0] ?? {};
      let value = item.text;
      if (item.type === "text") {
        try {
          value = JSON.parse(item.text);
        } catch {
          // plain text
        }
      }
      if (item.type === "image") {
        value = { image: pngSize(item.data) };
        if (s.shot) writeFileSync(`${logDir}/${s.shot}.png`, Buffer.from(item.data, "base64"));
      }
      say(
        label,
        s.call,
        JSON.stringify(args).slice(0, 160),
        res.isError ? "ERROR" : "ok",
        `${ms} ms`,
        "=>",
        JSON.stringify(value).slice(0, 400),
      );
      const ex = s.expect ?? { ok: true };
      const wantOk = ex.ok ?? !ex.error;
      if (wantOk && res.isError) throw new Error(`${label} ${s.call}: ${value}`);
      if (!wantOk && !res.isError)
        throw new Error(`${label} ${s.call}: expected an error, got ${JSON.stringify(value)}`);
      if (ex.error && !String(value).toLowerCase().includes(ex.error.toLowerCase()))
        throw new Error(
          `${label} ${s.call}: error ${JSON.stringify(value)} lacks ${JSON.stringify(ex.error)}`,
        );
      if (ex.json) subset(fillTyped(ex.json), value, `${label} ${s.call}`);
      if (ex.image) {
        if (!value?.image) throw new Error(`${label} ${s.call}: no image`);
        if (ex.image.maxWidth && value.image.w > ex.image.maxWidth)
          throw new Error(`${label} ${s.call}: image ${value.image.w} px wide`);
      }
      if (s.progress && (progress.get(token) ?? 0) < s.progress)
        throw new Error(`${label} ${s.call}: ${progress.get(token) ?? 0} progress notifications`);
      if (s.save) saved[s.save] = value;
      if (process.env.AGENT_DUMP)
        writeFileSync(`${logDir}/step${n + 1}.json`, JSON.stringify(value, null, 1));
    }
  }
} catch (e) {
  failed = e;
  say("FAIL", String(e?.message ?? e));
}
writeFileSync(`${logDir}/agent-log.txt`, log.join("\n") + "\n");
bridge.stdin.end();
kill();
setTimeout(() => process.exit(failed ? 1 : 0), 300);
