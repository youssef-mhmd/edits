// Sends every agent tool random arguments built from its schema (wrong types,
// missing keys, huge numbers, negative pages, empty and Arabic strings, paths
// that do not exist) on a Word PDF, a form and a damaged file.
// Passes when every call answers in time, nothing panics (a panic answers
// -32603) and the app still answers `ping` after each tool.
// usage: node scripts/agent-fuzz.mjs <out dir> [calls per tool, default 30] [seed]
// Needs a release build (npx tauri build --no-bundle).
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [outArg, perArg, seedArg] = process.argv.slice(2);
if (!outArg) {
  console.error("usage: node scripts/agent-fuzz.mjs <out dir> [calls per tool] [seed]");
  process.exit(2);
}
const PER = Number(perArg ?? 30);
let seed = Number(seedArg ?? Date.now() % 100000);
const logDir = resolve(outArg);
mkdirSync(logDir, { recursive: true });
const out = mkdtempSync(`${logDir}/work-`);
const repo = fileURLToPath(new URL("..", import.meta.url)).replace(/[\\/]+$/, "");
const exe = fileURLToPath(new URL("../target/release/edits.exe", import.meta.url));
const stateDir = mkdtempSync(`${tmpdir()}/edits-agent-fuzz-`);
const env = {
  ...process.env,
  EDITS_AGENT_PIPE: `edits-agent-fuzz-${process.pid}`,
  EDITS_NO_SINGLE_INSTANCE: "1",
  EDITS_STATE_DIR: stateDir,
  WEBVIEW2_USER_DATA_FOLDER: `${stateDir}/webview`,
};
const FILES = [
  "corpus/files/word/report-calibri.pdf",
  "corpus/files/forms/ar-11.pdf",
  "corpus/files/fuzzed/Lec 2 - Notes-fuzz-0.pdf",
];
/** Tools that wait for the reader or that would end the run. */
const SKIP = new Set([]);
const CALL_MS = 90000;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const lines = [];
const say = (...a) => {
  const line = a.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join(" ");
  lines.push(line);
  console.log(line);
};

// A small seeded generator, so a run can be repeated.
const rand = () => {
  seed = (seed * 1103515245 + 12345) % 2147483648;
  return seed / 2147483648;
};
const pick = (xs) => xs[Math.floor(rand() * xs.length)];

const app = spawn(exe, [], { env, stdio: ["ignore", "ignore", "pipe"] });
let appErr = "";
app.stderr.setEncoding("utf8");
app.stderr.on("data", (d) => (appErr += d));

const bridge = spawn(exe, ["--mcp"], { env, cwd: out, stdio: ["pipe", "pipe", "pipe"] });
let buf = "";
let rpcId = 0;
const pending = new Map();
bridge.stdout.setEncoding("utf8");
bridge.stdout.on("data", (d) => {
  buf += d;
  for (let i; (i = buf.indexOf("\n")) >= 0; buf = buf.slice(i + 1)) {
    const line = buf.slice(0, i);
    if (!line.trim()) continue;
    const msg = JSON.parse(line);
    if (pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    }
  }
});
bridge.stderr.setEncoding("utf8");
bridge.stderr.on("data", (d) => say("[bridge]", d.trim()));

function rpc(method, params, ms = CALL_MS) {
  const id = ++rpcId;
  return new Promise((res) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      res({ timeout: true });
    }, ms);
    pending.set(id, (m) => {
      clearTimeout(timer);
      res(m);
    });
    bridge.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
}
const call = (name, args, ms) => rpc("tools/call", { name, arguments: args }, ms);
const json = (r) => {
  const c = r.result?.content?.[0];
  if (r.result?.isError || c?.type !== "text") return null;
  try {
    return JSON.parse(c.text);
  } catch {
    return null;
  }
};

// ---- values from a schema ----
const STRINGS = [
  "",
  "x",
  "نص عربي",
  "the",
  "nope.pdf",
  "C:\\definitely-missing\\x.pdf",
  "مجلد\\ملف.pdf",
  "a".repeat(5000),
  "../../x",
  "\u0000",
  "{n} / {total}",
];
const INTS = [1, 2, 0, -1, -90, 90, 99999, 2 ** 53, 1.5, "1", null, true];
const NUMS = [0, 12.5, -5, 1e308, -1e308, 0.0001, "x", null];
function value(schema, tabs, depth = 0) {
  if (!schema || depth > 3 || rand() < 0.08) return pick([null, "x", 7, [], {}, true]);
  if (schema.enum) return rand() < 0.8 ? pick(schema.enum) : "bogus";
  switch (schema.type) {
    case "integer":
      return rand() < 0.5 ? pick([1, 1, 2, 3]) : pick(INTS);
    case "number":
      return rand() < 0.5 ? Math.round(rand() * 600) : pick(NUMS);
    case "string":
      return pick(STRINGS);
    case "boolean":
      return rand() < 0.85 ? rand() < 0.5 : pick(["yes", 0]);
    case "array": {
      if (rand() < 0.15) return pick([[], "x", [[1]]]);
      const n = pick([1, 2, 4, 4, 4, 3]);
      return Array.from({ length: n }, () => value(schema.items, tabs, depth + 1));
    }
    case "object":
      return pick([
        {},
        { page: 1, match: "the" },
        { page: 1, match: "the", all: true },
        { page: 1, rect: [10, 10, 200, 100] },
        { page: -3, rect: "x" },
        { id: 0, rect: [0, 0, 50, 50], kind: { type: "shape" } },
        { type: "doc", content: [{ type: "paragraph" }] },
        { type: "doc", content: "x" },
        { print: false, copy: "no" },
        null,
      ]);
    default:
      return pick([null, "x", 1, [1, 2], { a: 1 }]);
  }
}
function args(tool, tabs) {
  const props = tool.inputSchema?.properties ?? {};
  const required = new Set(tool.inputSchema?.required ?? []);
  const a = {};
  for (const [k, s] of Object.entries(props)) {
    if (!required.has(k) && rand() < 0.5) continue;
    if (required.has(k) && rand() < 0.1) continue;
    if (k === "tab" && rand() < 0.85 && tabs.length) a.tab = pick(tabs);
    else if (k === "page" && rand() < 0.6) a.page = pick([1, 1, 2]);
    else a[k] = value(s, tabs);
  }
  if (rand() < 0.1) a.junk = "x";
  return a;
}

// ---- the run ----
let failures = 0;
const fail = (...a) => {
  failures++;
  say("FAIL", ...a);
};
async function freshTabs(batch) {
  const list = json(await call("list_tabs", {}, 30000)) ?? [];
  for (const t of Array.isArray(list) ? list : (list.tabs ?? []))
    await call("close", { tab: t.tab ?? t.id, discard: true }, 30000);
  const tabs = [];
  for (const [i, f] of FILES.entries()) {
    const name = `b${batch}-${i}.pdf`;
    copyFileSync(resolve(repo, f), resolve(out, name));
    const r = json(await call("open", { path: name }, 60000));
    if (r?.tab) tabs.push(r.tab);
  }
  return tabs;
}

const init = await rpc("initialize", {
  protocolVersion: "2025-06-18",
  capabilities: {},
  clientInfo: { name: "agent-fuzz", version: "1" },
});
if (!init.result) {
  say("no initialize reply", init);
  process.exit(1);
}
bridge.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
const tools = (await rpc("tools/list", {})).result.tools.filter((t) => !SKIP.has(t.name));
say(`seed ${seedArg ?? "(time)"}; ${tools.length} tools x ${PER} calls`);
let batch = 0;
for (const tool of tools) {
  const tabs = await freshTabs(batch++);
  let errors = 0;
  for (let k = 0; k < PER; k++) {
    const a = args(tool, tabs);
    const t0 = Date.now();
    const r = await call(tool.name, a);
    const ms = Date.now() - t0;
    if (r.timeout) fail(tool.name, "no answer in", CALL_MS, "ms", a);
    else if (r.error?.code === -32603) fail(tool.name, "panicked", a);
    else if (r.error && r.error.code !== -32602) fail(tool.name, "protocol error", r.error, a);
    else if (r.result?.isError) errors++;
    if (ms > 20000) say("slow", tool.name, `${ms} ms`, a);
  }
  const ping = await rpc("ping", {}, 15000);
  if (ping.timeout || app.exitCode !== null) {
    fail(tool.name, "the app stopped answering");
    break;
  }
  say(`${tool.name}: ${PER} calls, ${errors} tool errors`);
}
if (/panicked/.test(appErr)) fail("the app's stderr shows a panic:", appErr.slice(0, 2000));
writeFileSync(`${logDir}/fuzz-log.txt`, lines.join("\n"));
bridge.stdin.end();
app.kill();
say(failures ? `${failures} failure(s)` : "fuzz: all calls answered, no panics");
process.exit(failures ? 1 : 0);
