# Agent control (MCP) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let AI agents control the running edits app over MCP (`edits.exe --mcp`), one tool call per app action, with every change shown live, undoable and saved as the reader's own.

**Architecture:** `edits.exe --mcp` is a stdio bridge that connects to (or starts) the app and copies MCP lines over a named pipe. Inside the app, `src-tauri/src/agent/` speaks MCP, keeps the tool catalog, runs heavy reads directly on the engine and sessions, and sends every other call to the front end as an `agent-call` event. `ui/src/agent.ts` runs it through the same App.svelte functions the ribbon uses, and the front end answers with `agent_reply`.

**Tech Stack:** Rust 1.88, Tauri 2, tokio named pipes (`tokio::net::windows::named_pipe`, already in the tree with feature `net`), serde_json, Svelte 5 / TypeScript, Node for the test driver. MCP JSON-RPC is written by hand (no `rmcp`): the protocol surface needed is four methods, and a new crate would fight the Rust 1.88 pin.

**Spec:** `docs/superpowers/specs/2026-12-04-agent-control-mcp-design.md`

## Global Constraints

- `edits-bench app` (cold start, first page, scroll, sharp, zoom) unchanged; nothing of the agent server runs before the first page is shown.
- `unsafe` stays denied; `shm.rs` is the only exception. No GPL/AGPL crates; `cargo deny check licenses` passes.
- Tools name documents by tab id, never `DocId`. Pages are numbered from 1. Geometry is PDF points, top-left origin, page /Rotate applied.
- Dialogs never open for agent calls; a missing argument is a tool error naming it.
- Overwriting an existing file that is not the tab's own needs `overwrite: true`.
- Default call timeout 30 s; OCR, compress and export send MCP progress notifications and have none.
- Setting "Let AI agents control edits", on by default; off means the pipe is never opened.
- Interface text in English and Arabic in `ui/src/i18n.svelte.ts`; colours from `app.css` variables; no `:has()`, nothing animating while a document opens.
- Pipe name `\\.\pipe\edits-agent-<USERNAME>`, created with `reject_remote_clients(true)`.
- Stdout of `--mcp` carries only MCP messages; logs go to stderr.
- `tests/close.ps1` passes: the pipe thread never holds the app open.

## Review Focus

1. **The reader is busy** (a dialog open, the page grid showing, `busy` set, a paragraph open in the editor): an agent edit must wait its turn in `editQueue` or fail with "edits is busy: <what>". It must not be dropped silently. App.svelte's `edit()` returns early when `busy`, so agent handlers use `runEdit`. Test: Task 5, `busy-call` scenario.
2. **The tab closes during a call** (the reader closes it, or a page change rebuilds its viewer): the call fails with "tab N was closed" or finishes on the new viewer. It must never act on a stale `Viewer`. Test: Task 5, `closed-tab` scenario.
3. **Relative, Arabic or spaced paths from the agent's folder:** paths resolve against the bridge's working directory, not the app's. Test: Task 4, `bridge_sends_cwd`; Task 5 opens `corpus/files/word/*` by a relative path containing Arabic.
4. **A protected file opened with no password:** `open` returns "password required" naming the `password` argument, and no dialog appears. Test: Task 5, `open-protected` scenario.
5. **The app is closed while an agent is connected:** pending calls fail at once with "edits closed", the next call starts the app again, and close.ps1 still passes. Test: Task 4, `bridge_reconnects`, and Task 14 runs close.ps1 with a bridge attached.

---

### Task 1: MCP protocol core and tool catalog

**Files:**
- Create: `src-tauri/src/agent/mod.rs`, `src-tauri/src/agent/rpc.rs`, `src-tauri/src/agent/tools.rs`
- Modify: `src-tauri/src/lib.rs` (add `mod agent;`)

**Interfaces:**
- Produces:
  - `enum Route { Front, Rust }`
  - `struct Tool { name: &'static str, description: &'static str, schema: fn() -> serde_json::Value, route: Route, long: bool }` (`long` means progress and no timeout)
  - `fn catalog() -> &'static [Tool]`, `fn find(name: &str) -> Option<&'static Tool>`
  - `trait Runner: Send + Sync { fn call(&self, tool: &'static Tool, args: Value, progress: Progress) -> BoxFuture<Result<Content, String>> }`
  - `enum Content { Json(Value), Image { png: Vec<u8> }, Text(String) }`
  - `struct Progress` (wraps an optional progress token and a sender of JSON-RPC notifications; `fn report(&self, done: u64, total: u64, message: &str)`)
  - `async fn handle_line(line: &str, runner: &dyn Runner, out: &Sender<String>) -> Option<String>`: one JSON-RPC message in, an optional response out.
- Methods handled: `initialize` (answer the client's `protocolVersion` if it is one of `["2025-06-18", "2025-03-26", "2024-11-05"]`, else `"2025-06-18"`; capabilities `{tools: {}}`; serverInfo name `edits`, version from `CARGO_PKG_VERSION`), `notifications/initialized` (no reply), `ping`, `tools/list`, `tools/call`. Unknown method: error -32601. Bad JSON: -32700. Tool errors are results with `isError: true` and a text item, not JSON-RPC errors. `Content::Json` becomes a text item with the pretty JSON; `Image` becomes `{type: "image", mimeType: "image/png", data: base64}`.
- Arguments are checked against the tool's schema before `Runner::call` (required keys present, types of top-level properties). This is a small hand check, not a JSON-schema crate.

- [ ] **Step 1: Write failing tests in `rpc.rs`:** `initialize_echoes_known_version`, `initialize_unknown_version_gets_ours`, `tools_list_has_every_catalog_tool`, `unknown_method_is_32601`, `bad_json_is_32700`, `missing_required_arg_is_tool_error` (asserts `isError == true` and the message contains the argument's name), `notification_gets_no_reply`, `image_content_is_base64_png`. Use a fake `Runner` that echoes its args.
- [ ] **Step 2: Write failing tests in `tools.rs`:** `names_unique_and_snake_case`, `every_schema_is_an_object_with_properties`, `every_description_under_200_chars`.
- [ ] **Step 3: Run** `cargo test -p edits -- agent::` and see them fail.
- [ ] **Step 4: Implement.** The catalog starts with the Documents tools from Task 5 (names below); later tasks add their own entries.
- [ ] **Step 5: Run the tests (they pass) plus `cargo clippy --workspace --all-targets -- -D warnings`.**
- [ ] **Step 6: Commit** `M12: MCP protocol core and tool catalog`.

### Task 2: Points to page fractions

**Files:**
- Create: `ui/src/agentgeom.ts`, `ui/src/agentgeom.test.ts` (or the project's existing TS test setup; if none, a `node --test` file run by `npm run check`)

Conversion lives in the front end because the viewer already holds page sizes and rotation, and every command takes unrotated page fractions.

**Interfaces:**
- Produces: `toFractions(page: PageSize, pts: number[][]): number[][]` and `toPoints(page: PageSize, fr: number[][]): number[][]`, plus `rectToFractions` and `rectToPoints` for `[x0, y0, x1, y1]` (the result is normalised so x0 < x1 and y0 < y1). `PageSize` is the existing type from `api.ts` (width, height and rotation as `DocInfo.pages` has them).

- [ ] **Step 1: Failing tests:** a round trip for rotation 0, 90, 180 and 270 on a 612×792 page; point (0,0) at rotation 90 maps to the shown top-left; `rectToFractions([0,0,612,792])` at rotation 0 is `[0,0,1,1]`.
- [ ] **Step 2: Run them (they fail), implement, run them (they pass), then `npm run lint; npm run check`.**
- [ ] **Step 3: Commit** `M12: agent coordinates`.

### Task 3: Pipe host in the app

**Files:**
- Create: `src-tauri/src/agent/host.rs`
- Modify: `src-tauri/src/lib.rs` (manage `agent::AgentState`; register commands `agent_start`, `agent_reply`, `agent_tabs`), `ui/src/App.svelte` (call `agent_start` once after the first page of the first document is shown, or 2 s after mount with no document, only if the setting is on)

**Interfaces:**
- Consumes: `rpc::handle_line`, `Runner`.
- Produces:
  - `pub fn pipe_name() -> String` gives `\\.\pipe\edits-agent-` plus `USERNAME`, with characters outside `[A-Za-z0-9_-]` replaced by `_`.
  - `AgentState { started: AtomicBool, pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>, tabs: Mutex<Vec<TabRef>>, log: Mutex<VecDeque<CallLog>>, clients: AtomicUsize }`
  - `#[tauri::command] fn agent_start(app: AppHandle)`, idempotent. It loops on a tokio named-pipe server (`ServerOptions::new().reject_remote_clients(true)`; the first instance uses `first_pipe_instance(true)`, so a second app instance (UI tests with `EDITS_NO_SINGLE_INSTANCE`) fails quietly and logs). It reads lines, calls `handle_line` and writes the replies. It emits `agent-clients` (count) whenever a client connects or leaves.
  - `#[tauri::command] fn agent_tabs(tabs: Vec<TabRef>)` where `TabRef { tab: u32, doc: Option<u32>, path: String, writer: bool }`. The front end sends it whenever tabs change, so Rust-routed reads can map a tab to a `DocId`.
  - `AppRunner` implements `Runner`. `Route::Front` emits `agent-call {id, tool, args}` and awaits the oneshot with a 30 s timeout (none when `long`). `Route::Rust` calls `agent::direct::run(app, tool, args, progress)`, added in Task 6. Each call is appended to `log`, keeping the last 50 (`CallLog { tool, ok, ms, at }`).
  - `#[tauri::command] fn agent_reply(id: u64, ok: bool, value: Value)` resolves the pending call.
  - `#[tauri::command] fn agent_progress(id: u64, done: u64, total: u64, message: String)` forwards progress for front-routed long calls.
- Env `EDITS_AGENT_PIPE` overrides the pipe name, for tests and for UI runs beside the reader's app.

- [ ] **Step 1: Failing test `host_answers_initialize`** (in `host.rs`, tokio test). Start the server on a pipe named from a fresh value, open it as a client with `std::fs::OpenOptions` (safe Rust), write an `initialize` line, and read a line back whose `result.serverInfo.name == "edits"`.
- [ ] **Step 2: Failing test `front_call_times_out`.** A Front tool with no reply gives `isError` with "timed out after 30 s". Use a test-only timeout of 50 ms through a `Duration` field on `AppRunner`.
- [ ] **Step 3: Run (fail), implement, run (pass).**
- [ ] **Step 4: `cargo clippy`, then commit** `M12: agent pipe host`.

### Task 4: The `--mcp` bridge

**Files:**
- Create: `src-tauri/src/agent/bridge.rs`
- Modify: `src-tauri/src/main.rs` (after `serve_if_requested`: `if edits_app::agent::bridge_if_requested() { return; }`), `src-tauri/src/lib.rs` (make `agent` public enough for that one function; `files_from_argv` and `Args::parse` skip `--mcp`)

**Interfaces:**
- Produces: `pub fn bridge_if_requested() -> bool` (true when argv[1] is `--mcp`; runs the bridge until stdin closes).
- Behaviour: connect to `pipe_name()` (or `EDITS_AGENT_PIPE`). If no app is listening, start the current exe with no arguments (detached) and retry every 200 ms for up to 10 s. Then stdin lines go to the pipe and pipe lines to stdout (flushed after every line). Right after connecting, send `{"jsonrpc":"2.0","method":"edits/cwd","params":{"cwd":"<absolute cwd>"}}`; the host keeps a cwd per connection and resolves relative paths against it. If the pipe breaks, answer every request still in flight with error -32000 "edits closed", then reconnect (starting the app if needed) when the next request arrives. If the app reports the setting is off (the host never starts, so the connect times out), answer with -32000 "edits is not accepting agents: turn on Settings > Let AI agents control edits". Since an unstarted host looks the same as a closed setting, the bridge first checks for a running edits.exe process. When the app is running and the pipe never appears, it sends this message.

- [ ] **Step 1: Failing tests in `bridge.rs`,** run against an in-process fake host on a test pipe: `bridge_sends_cwd` (the first line the host sees is `edits/cwd`), `bridge_forwards_both_ways`, `bridge_reconnects` (the host drops the connection mid-request; the client gets -32000 "edits closed"; a new host comes up; the next request succeeds). Drive the bridge through a `run(stdin: impl BufRead, stdout: impl Write, connect: impl Fn() -> io::Result<File>)` inner function so tests need no real process.
- [ ] **Step 2: Run (fail), implement, run (pass).**
- [ ] **Step 3: Manual check:** `npx tauri build --no-bundle`, then pipe `initialize` into `target/release/edits.exe --mcp` with no app running; the app opens and the reply prints.
- [ ] **Step 4: Commit** `M12: edits --mcp bridge`.

### Task 5: Front-end dispatcher, document tools and the agent test driver

**Files:**
- Create: `ui/src/agent.ts`, `scripts/agent-drive.mjs`, `tests/agent/documents.json`, `tests/agent/busy-call.json`, `tests/agent/closed-tab.json`, `tests/agent/open-protected.json`
- Modify: `ui/src/App.svelte` (register handlers; send `agent_tabs` from an `$effect` on `tabs`), `ui/src/api.ts` (`agentReply`, `agentTabs`, `agentStart`, `agentProgress`), `src-tauri/src/agent/tools.rs` (entries)

**Interfaces:**
- Produces (`agent.ts`): `type Handler = (args: any, ctx: { progress(done: number, total: number, msg: string): void }) => Promise<unknown>`; `registerAgent(handlers: Record<string, Handler>): () => void`, which listens for `agent-call`, runs the handler and replies; it throws `"no handler for <tool>"` for unknown tools. `AgentError` is a class whose message goes to the agent as is.
- App.svelte keeps its tab logic. Handlers are closures defined in App.svelte (they need `tabs`, `open`, `runEdit`, `changed`) and passed to `registerAgent`. Helper `agentTab(tab: number): Tab` throws `tab N was closed` / `no tab N`. Edits use `runEdit(tab.id, ...)`; reads check `busy` and fail with `edits is busy: <reason>` only where the ribbon itself would refuse.
- Tools (Front): `list_tabs` gives `[{tab, path, name, pages, dirty, can_undo, can_redo, active, writer}]`. `open {path, password?}` gives `{tab, pages}`, resolves the path against the connection's cwd (the host adds `_cwd` to args before sending), and returns "password required: pass `password`" instead of showing the dialog. `new_document {size?, margins?}`, `close {tab, discard?: bool}` (fails with unsaved changes unless `discard`), `save {tab, path?, overwrite?}`, `undo {tab}`, `redo {tab}`, `status {tab}`, `activate_tab {tab}`, `go_to {tab, page, y?}` (`y` in points).
- `agent-drive.mjs FILE_DIR tests/agent/<scenario>.json OUTDIR` starts `target/release/edits.exe --mcp` with `EDITS_AGENT_PIPE` and `EDITS_STATE_DIR` set to temp values and `EDITS_NO_SINGLE_INSTANCE=1`. It sends `initialize` and then each step `{call, args, expect}`; `expect` holds `ok`, `error_contains`, or `json` (a subset match). It writes a log to OUTDIR and exits non-zero on the first failure. Steps may hold `{"ui": <step>}` to reuse a `ui-drive.mjs` action (click, wait) over DevTools, which the busy-call test needs.

- [ ] **Step 1: Write `documents.json`:** open `corpus/files/real/scan_original.pdf`, then a file by a relative path containing Arabic from `corpus/files/word`. `list_tabs` shows 2. Close the second. `save` with a `path` to an existing temp file and no `overwrite` must fail with "overwrite". `undo` on a clean tab returns can_undo false. `go_to` page 1 succeeds.
- [ ] **Step 2: Write `busy-call.json`** (open the Protect dialog through `ui`, then call `undo`; expect "busy" or success once the dialog closes, never a hang past 30 s), **`closed-tab.json`** (open, close the tab through `ui`, then `status` gives "tab 1 was closed" or "no tab 1"), and **`open-protected.json`** (a `-user-<pw>.pdf` corpus file with no password expects `error_contains: "password"`; with the password it is ok).
- [ ] **Step 3: Run them against a build without handlers; they fail.**
- [ ] **Step 4: Implement, build with `npx tauri build --no-bundle`, run all four (they pass), then `npm run lint; npm run check`.**
- [ ] **Step 5: Commit** `M12: agent dispatcher and document tools`.

### Task 6: Direct reads in Rust

**Files:**
- Create: `src-tauri/src/agent/direct.rs`
- Modify: `tools.rs` (entries with `Route::Rust`)
- Test: `tests/agent/reading.json`

**Interfaces:**
- Consumes: `AgentState.tabs`, `AppState.engine`, `edit::with_session`, and the existing command functions in `nav.rs`, `text.rs`, `edit.rs`, `forms.rs`, `textedit.rs`, `objedit.rs`, `linkedit.rs`, `items.rs`, `document.rs`, `state.rs` (call their inner logic; where a command body is only reachable as a `#[tauri::command]`, move it into a `pub(crate) fn` the command and `direct.rs` both call).
- Produces: `pub async fn run(app: &AppHandle, tool: &Tool, args: Value, progress: Progress) -> Result<Content, String>`.
- Tools, all `{tab, ...}`, positions converted to points by `direct.rs` with the same arithmetic as Task 2 (a Rust copy in `agent/geom.rs`, with the same four rotation tests): `info` (pages with size and rotation, properties, security, field count), `page_text {page}` (lines in reading order, each `{text, box}`), `search {query, case?, whole?}` (matches `{page, text, boxes}`, capped at 500 with `truncated`), `outline`, `links {page}`, `page_image {page, width? = 1200, dpi?}` (PNG; width capped at 2400 px, `Engine::render_page`, priority below visible tiles), `annotations {page?}`, `fields`, `paragraphs {page}`, `objects {page}`, `items {page}`, `fonts`, `properties`, `hidden_data`, `signatures` (names only), `security`.

- [ ] **Step 1: Failing Rust tests in `geom.rs`** (the four rotations), then `reading.json`: `page_text` on a corpus Word file contains a known phrase; `search` finds it with a box inside the page; `page_image` returns an image item; `page_image {width: 99999}` returns at most 2400 px wide (the driver decodes the PNG header); `page_text {page: 0}` is an error naming `page`.
- [ ] **Step 2: Run (fail), implement, run (pass), then `cargo clippy`.**
- [ ] **Step 3: Commit** `M12: agent reads`.

### Task 7: Comment tools

**Files:** Modify `ui/src/App.svelte` (handlers), `tools.rs`. Test: `tests/agent/comment.json`.

**Interfaces:**
- `annotate {tab, page, kind, match?, occurrence? = 1, rects?, rect?, line?, ink?, color?, fill?, opacity?, width?, arrow?, contents?, font_size?, label?, image_path?}`. `kind` is one of the existing `AnnotKind` values. `match` finds the text on the page (the same search as `search`, limited to `page`) and uses its line boxes as `rects`. With no match: "text not found on page N". Points go through `rectToFractions`, then into `NewAnnot` and `annotAdd` through `runEdit`. Colours default to the ribbon's current defaults. Returns `{id}` plus status.
- `annotation_update {tab, id, move?: [dx, dy], rect?, style?, contents?}` and `annotation_remove {tab, id}` map to `annot_move`, `annot_resize`, `annot_style` and `annot_remove`.

- [ ] **Step 1: `comment.json`:** highlight by `match`; `annotations` lists it with the matched box; `undo` removes it; add a note and a text box with Arabic text, move one, restyle one, remove one; `save` and reopen; `annotations` still lists them.
- [ ] **Step 2: Run (fail), implement, run (pass), lint and check, commit** `M12: agent comment tools`.

### Task 8: Pages, forms and signing tools

**Files:** Modify `App.svelte`, `tools.rs`. Test: `tests/agent/pages.json`, `tests/agent/forms.json`.

**Interfaces:**
- Pages, each a `pageEdit` round trip ending in `changed` (so `replaceViewer` runs): `pages_move {tab, pages, to}`, `pages_rotate {tab, pages, degrees}`, `pages_delete`, `pages_duplicate`, `pages_insert_blank {tab, at, count?, size?}`, `pages_insert_pdf {tab, at, path, pages?}`, `pages_insert_images {tab, at, paths}`, `pages_crop {tab, pages, box}` (points), `header_footer {tab, add?: {...as HeaderDialog}, remove?: bool}`, `pages_extract {tab, pages, path, overwrite?}`, `split {tab, every? | ranges?, folder, overwrite?}`, `merge {paths, path, overwrite?}`, `images_to_pdf {paths, path, overwrite?}`. Page numbers come in from 1 and go to the commands as indexes.
- Forms: `field_set {tab, field, value}` (the field is named as `fields` lists it), `flatten {tab}`, `sign {tab, page, rect, signature? | png_path?}`.

- [ ] **Step 1: Scenarios:** pages.json moves page 3 to 1, rotates, deletes, inserts a blank page, undoes twice and checks `info` page counts after each step; `merge` onto an existing path without `overwrite` fails. forms.json, on a corpus form, sets a text field (Arabic value), a checkbox and a choice; reads them back with `fields`; saves, reopens and reads again; flattens; `fields` is then empty.
- [ ] **Step 2: Run (fail), implement, run (pass), lint and check, commit** `M12: agent page and form tools`.

### Task 9: Content editing tools

**Files:** Modify `App.svelte`, `tools.rs`. Test: `tests/agent/content.json`.

**Interfaces:**
- `paragraph_set {tab, page, paragraph, text?, style?}` (`paragraph` is the index from `paragraphs`; `style` fields as `ParaBar` sets them), `paragraph_split {tab, page, paragraph, line}`, `paragraph_join {tab, page, paragraph}`, `object_set {tab, page, object, move? | rect? | replace_path? | delete?}`, `link_set {tab, page, link?, rect, uri? | dest_page?, delete?}`, `bookmark_edit {tab, op, ...}` (the ops `Sidebar.svelte` sends), `items_set {tab, page, items}` (the whole list in points, as `items` returns it), `scan_set {tab, page, line, text}`.
- If a paragraph is open in the reader's editor on the same page, the call fails with "edits is busy: a paragraph is being edited on page N".

- [ ] **Step 1: `content.json`:** change a paragraph's text in a Word corpus file and read it back through `paragraphs`; do the same with an Arabic paragraph; split a paragraph, then join it again; move an image; add a link to page 2; add a bookmark; add a text-box item and a table item; save, reopen and check each. Then run `edits-bench damage-check` (it must be unchanged, since the tools only call existing paths).
- [ ] **Step 2: Run (fail), implement, run (pass), lint and check, commit** `M12: agent content tools`.

### Task 10: OCR and Document tab tools

**Files:** Modify `App.svelte`, `tools.rs` (these entries have `long: true`). Test: `tests/agent/document.json`, `tests/agent/ocr.json`.

**Interfaces:**
- `ocr {tab, pages?, language?}` waits for the run to finish, reporting progress through `ctx.progress` from the existing `ocr-progress` events, and returns `{pages_done}`. `ocr_status {tab}`, `ocr_cancel {tab}`.
- `redact {tab, mark?: {page, match? | rect}, apply?: bool}`; marking is an annotation of kind Redact, and applying uses `rewriteSave`'s path. `protect {tab, user_password?, owner_password?, permissions?, path?, overwrite?}`. `properties_set {tab, title?, author?, subject?, keywords?}`. `clean {tab, ...HiddenData options}`. `compress {tab, level, path?, overwrite?}`. `export {tab, format: "png"|"jpeg"|"txt", dpi?, pages?, folder | path, overwrite?}`. Every whole-file rewrite reopens the tab as the ribbon does.

- [ ] **Step 1: Scenarios:** document.json redacts a matched word and applies; `page_text` no longer has it; `search` finds nothing. It also protects with a password, closes, opens without the password (error), opens with it (ok), sets the properties to an Arabic title and reads them back, then compresses and exports to TXT (the file exists and contains a known phrase). ocr.json runs on a copy of `scan_original.pdf` (it needs the OCR models): the driver sees at least one progress notification; `page_text` afterwards is not empty.
- [ ] **Step 2: Run (fail), implement, run (pass), lint and check, commit** `M12: agent OCR and document tools`.

### Task 11: Writer tools

**Files:** Modify `App.svelte` (or `ui/src/writer/writer.ts` if it owns the document), `tools.rs`. Test: `tests/agent/writer.json`.

**Interfaces:** `writer_new {}` returns `{tab}`. `writer_open {path}`. `writer_get {tab}` returns the ProseMirror JSON. `writer_set {tab, doc}` replaces the document as one undo step, its nodes checked against `ui/src/writer/schema.ts` (`Node.fromJSON` throws, giving a tool error). `writer_save {tab, path?, overwrite?}`. `writer_export {tab, path, overwrite?}` writes a PDF. The writer loads with `import()` as today; the first writer call pays that cost, not start-up.

- [ ] **Step 1: `writer.json`:** create a document with an Arabic heading and an English paragraph, export it to PDF, open the PDF, and find both with `page_text`. Invalid JSON for a node gives `isError`.
- [ ] **Step 2: Run (fail), implement, run (pass), lint and check, commit** `M12: agent writer tools`.

### Task 12: The reader stays in control

**Files:** Create `ui/src/AgentMarker.svelte`. Modify `ui/src/App.svelte` (title bar), `ui/src/SettingsDialog.svelte`, `ui/src/i18n.svelte.ts`, `src-tauri/src/agent/host.rs` (`agent_log` and `agent_disconnect` commands; the setting stored with the other state in `state.rs`). Test: `tests/ui/agent.json`.

**Interfaces:**
- The marker shows only while `agent-clients > 0`. It is a title-bar button labelled "Agent connected" (Arabic: "وكيل متصل") with an `aria-label`, so the command palette finds it. Its popover lists the last 20 calls (tool, ok, ms) from `agent_log`, plus a Disconnect button: `agent_disconnect` drops every connection, and the bridge's next call reconnects. Design values from `app.css` and a hover rule.
- Settings: "Let AI agents control edits" (Arabic: "السماح لوكلاء الذكاء الاصطناعي بالتحكم في edits"), on by default. Turning it off drops connections and stops the server; turning it on starts it.
- Keys go into both languages.

- [ ] **Step 1: `tests/ui/agent.json`:** the UI driver launches the app; a side process (`agent-drive.mjs` with one `list_tabs` call held open) connects; the marker appears; clicking it shows `list_tabs`; Disconnect hides it. With the setting off, `agent-drive` gets "not accepting agents". Then run `tests/ui/design.json`: no visible control without a hover rule.
- [ ] **Step 2: Run (fail), implement, run (pass), lint and check, commit** `M12: agent marker and setting`.

### Task 13: Robustness

**Files:** Create `scripts/agent-fuzz.mjs`.

- [ ] **Step 1:** For every tool in `tools/list`, send 30 calls with random arguments built from its schema (wrong types, missing keys, huge numbers, negative pages, empty strings, Arabic strings, paths that do not exist), on three corpus files including one fuzzed damaged file. Pass when every call returns within its timeout, the app is still alive (`ping`) and nothing panics (look in stderr for `panicked`).
- [ ] **Step 2:** Run it, then fix what it finds in the tool that failed. Add any file that crashes or hangs to the corpus. Commit `M12: agent fuzz and fixes`.

### Task 14: Benchmarks, close and docs

**Files:** Modify `docs/milestones.md` (new `## M12: Agent control` with boxes for Tasks 1–13 and a notes line with the numbers), `CLAUDE.md` (an architecture note: bridge, host, routes, `agent.ts`, the driver, `EDITS_AGENT_PIPE`), `docs/user-guide.md` (connecting Claude Code, `claude mcp add edits -- "C:\Program Files\edits\edits.exe" --mcp`, and Claude Desktop's config), `README` if it lists features.

- [ ] **Step 1:** Run `edits-bench core` and `edits-bench app` (latin-text-2000p, three sets of 5) on `main`'s build and this branch's. Cold start, first page, scroll, sharp and zoom must be within the noise the milestone notes record. A regression blocks.
- [ ] **Step 2:** Run `tests/close.ps1` twice, once with an `agent-drive.mjs` connection open while the window closes; both pass.
- [ ] **Step 3:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`, then every `tests/agent/*.json` scenario.
- [ ] **Step 4:** Write the docs and record the numbers in the M12 notes, then commit `M12: docs and benchmarks`.
