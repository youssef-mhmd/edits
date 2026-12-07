// Holds an agent connection (edits.exe --mcp) open while tests/close.ps1
// closes the window ("agent connected" case). Writes READY_FILE once the app
// has answered, then keeps the connection for 20 s.
// usage: node tests/close-agent.mjs EXE PIPE READY_FILE
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";

const [exe, pipe, ready] = process.argv.slice(2);
const bridge = spawn(exe, ["--mcp"], { env: { ...process.env, EDITS_AGENT_PIPE: pipe } });
let buf = "";
bridge.stdout.setEncoding("utf8");
bridge.stdout.on("data", (d) => {
  buf += d;
  if (buf.includes('"id":2')) writeFileSync(ready, buf);
});
const send = (m) => bridge.stdin.write(JSON.stringify(m) + String.fromCharCode(10));
send({
  jsonrpc: "2.0",
  id: 1,
  method: "initialize",
  params: {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: "close-test", version: "1" },
  },
});
send({ jsonrpc: "2.0", method: "notifications/initialized" });
send({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "list_tabs", arguments: {} } });
setTimeout(() => {
  bridge.kill();
  process.exit(0);
}, 20000);
