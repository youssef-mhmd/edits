// The bridge starts edits when none runs; the app it starts must not hold the
// agent's stdio. Otherwise the agent's pipe stays open until edits closes, and
// a client waiting for the bridge to finish waits forever.
// usage: node scripts/bridge-pipe-check.mjs [edits.exe]   (no edits may be running on the test pipe)
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repo = resolve(fileURLToPath(import.meta.url), "../..");
const exe = process.argv[2] ?? join(repo, "target", "release", "edits.exe");
const state = mkdtempSync(join(tmpdir(), "edits-bridge-pipe-"));
const env = {
  ...process.env,
  EDITS_AGENT_PIPE: `edits-agent-pipecheck-${process.pid}`,
  EDITS_STATE_DIR: state,
  EDITS_NO_SINGLE_INSTANCE: "1",
  WEBVIEW2_USER_DATA_FOLDER: join(state, "webview"),
};
const NL = String.fromCharCode(10);

/** edits.exe processes with no arguments started from this exe after `since`: the app the bridge started. */
function startedApps(since) {
  const ps = `Get-CimInstance Win32_Process -Filter "Name='edits.exe'" | Where-Object { $_.ExecutablePath -eq '${exe.replace(/'/g, "''")}' -and $_.CreationDate -ge [datetime]'${since.toISOString()}' -and $_.CommandLine -notmatch '--' } | ForEach-Object { $_.ProcessId }`;
  const out = execFileSync("powershell", ["-NoProfile", "-Command", ps], { encoding: "utf8" });
  return out.split(/\s+/).filter(Boolean).map(Number);
}

const since = new Date(Date.now() - 1000);
const t0 = Date.now();
const b = spawn(exe, ["--mcp"], { env, stdio: ["pipe", "pipe", "ignore"] });
let replied = false;
b.stdout.on("data", (d) => (replied ||= String(d).includes('"id":1')));
// Node may report either first: the pipe closing or the bridge ending.
const exited = new Promise((r) => b.on("exit", () => r(Date.now())));
const closed = new Promise((r) => b.stdout.on("close", () => r(Date.now())));
const init = {
  protocolVersion: "2025-06-18",
  capabilities: {},
  clientInfo: { name: "pipe-check", version: "1" },
};
b.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: init }) + NL);
b.stdin.end();

const never = new Promise((r) => setTimeout(() => r(0), 25000));
const exitAt = await Promise.race([exited, never]);
const closeAt = exitAt ? await Promise.race([closed, new Promise((r) => setTimeout(() => r(0), 5000))]) : 0;
for (const pid of startedApps(since)) {
  try {
    process.kill(pid);
  } catch {
    // already gone
  }
}
if (!replied) {
  console.log("FAIL  the bridge never answered initialize");
  process.exit(1);
}
if (!exitAt) {
  console.log("FAIL  the bridge did not end after its input closed");
  process.exit(1);
}
if (!closeAt) {
  console.log("FAIL  the agent's pipe stayed open after the bridge ended: the app it started holds it");
  process.exit(1);
}
console.log(
  `PASS  the bridge started edits, answered and ended; its pipe closed with it (${Math.max(0, closeAt - exitAt)} ms)`,
);
