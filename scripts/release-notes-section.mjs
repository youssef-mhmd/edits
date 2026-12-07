// Prints one version's notes from docs/release-notes.md, for the GitHub
// release page (and the updater's latest.json).
//
//   node scripts/release-notes-section.mjs v1.1.0
//
// The section is everything under "## 1.1.0 (...)" up to the next "## "
// heading. Fails when the version has no section, so a release is never
// published without its notes.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const version = (process.argv[2] ?? "").replace(/^v/, "");
if (!/^\d+\.\d+\.\d+$/.test(version)) {
  console.error(`usage: release-notes-section.mjs vX.Y.Z (got "${process.argv[2] ?? ""}")`);
  process.exit(2);
}
const file = join(dirname(fileURLToPath(import.meta.url)), "..", "docs", "release-notes.md");
const lines = readFileSync(file, "utf8").split(/\r?\n/);
const start = lines.findIndex((l) => l === `## ${version}` || l.startsWith(`## ${version} `));
if (start < 0) {
  console.error(`docs/release-notes.md has no section for ${version}`);
  process.exit(1);
}
let end = lines.findIndex((l, i) => i > start && l.startsWith("## "));
if (end < 0) end = lines.length;
const body = lines.slice(start + 1, end).join("\n").trim();
if (!body) {
  console.error(`the section for ${version} in docs/release-notes.md is empty`);
  process.exit(1);
}
process.stdout.write(body + "\n");
