# Agent control: an MCP server for edits

## Why

AI agents should be able to work in edits the way the reader does: open PDFs, read them, edit them and use every feature of the app, with one tool call per action. No agent should have to write a script to change a PDF. The reader sees the work happen in their own window, can undo it, and can take over at any point.

## Goals

- An agent connected over MCP can do everything the ribbon, title bar, sidebar and dialogs can do: open and close documents, navigate, read text, search, annotate, organise pages, fill and flatten forms, sign, edit paragraphs, objects, links and bookmarks, add page items, OCR, redact, protect, set properties, clean, compress, export, print to file, and write `.edoc` documents.
- The agent's edits are the reader's edits: same tabs, same undo history, same crash recovery, same save. Nothing the agent does is hidden until a save.
- Agents can see what they are working on: page text with positions, paragraphs, annotations, fields, objects, items, and a picture of any page.
- Standard MCP over stdio, so Claude Code, Claude Desktop and other clients connect with one config line: `edits.exe --mcp`.

## Non-goals

- No headless mode in this work (approach B). The tool layer is kept clean enough that a headless host can be added later (approach C).
- No new editing features. Tools expose what the app already does.
- No remote access. The server is for agents on the same machine and the same Windows user.

## Anti-goals (a failure even if it works)

- Any cost to start-up or the first page. `edits-bench app` must be unchanged; nothing of the agent server runs until an agent connects.
- The window getting out of step with the file: an agent edit that the screen does not show, or a tab that shows stale pages.
- An agent able to make the app hang or crash with bad arguments, or a malformed PDF reaching the app through the agent and crashing it.
- Silent data loss: the agent overwriting a file the reader did not expect to change, with no undo.

## Constraints

- Speed rules (CLAUDE.md): the interface never waits on PDFium; agent calls go through the same engine queue as everything else.
- No GPL/AGPL dependencies; `cargo deny check licenses` passes. Rust 1.88 limits crate versions.
- `unsafe` stays denied (only `shm.rs` is excepted). Named pipes through tokio are safe Rust.
- The release exe is a Windows-subsystem program. Stdio still works when a client starts it with redirected pipes, which is how MCP clients start servers.

## Approaches

- **A. Inside the running app (picked).** edits.exe hosts the agent server; `edits.exe --mcp` is a stdio bridge that starts the app if needed and talks to it over a local pipe. Edits show live, share undo and save.
- **B. Headless.** A separate program linking `edits-core` and `edits-edit` with its own sessions. Good for batch work, but the reader cannot watch, and the Tauri glue would be duplicated. Not now.
- **C. Both,** through one shared tool layer. The natural end point; A first, with the tool layer kept free of window code where it can be.

The reader picked A because "full control of the app's features" means the agent working in edits as they do, in view.

## Design

### Pieces

1. **Bridge (`edits.exe --mcp`).** Checked in `main` before Tauri starts, after `worker::serve_if_requested()`. It speaks MCP (JSON-RPC 2.0, newline-delimited, over stdin/stdout). It connects to the app's pipe `\\.\pipe\edits-agent-<user SID or name>`; if no app is listening, it starts `edits.exe` (normal single-instance launch) and retries for up to 10 s. It forwards requests and responses unchanged. If the app closes, pending calls fail with a clear error and the bridge reconnects (starting the app again) on the next call. Logs go to stderr, never stdout.
2. **Agent host in the app (`src-tauri/src/agent.rs`).** It opens the pipe server lazily: a thread started after the first page is shown (or 2 s after start-up with no file), so start-up pays nothing. It handles the MCP handshake (`initialize`, `tools/list`, `tools/call`), validates arguments against each tool's schema, and runs the call. Several bridges may connect; calls are taken one at a time per document.
3. **Front-end dispatcher (`ui/src/agent.ts`).** Most tools run through the front end, so tabs, viewers and the history stay exactly as they would after a click. The host sends `agent-call {id, tool, args}` as a Tauri event; `agent.ts` runs it through the same paths the ribbon uses (`open`, `runEdit`/`pageEdit`, `changed`, `replaceViewer`, `rewriteSave`, dialogs' own functions without their UI) and answers with the command `agent_reply(id, result | error)`. Edits go through `editQueue`, so agent and reader edits reach the history in order.
4. **Direct reads in Rust.** Calls that only read and are heavy go straight to the engine and session in Rust and never touch the WebView: page pictures (`Engine::render_page`, PNG, size capped), page text, search, and lists of paragraphs, annotations, fields, objects and items. They still name documents by tab.

### Documents and coordinates

- Tools name a document by a `tab` id returned by `open` / `list_tabs`, not by the engine's `DocId`, which changes when a tab's viewer is rebuilt.
- Geometry crosses the tool boundary in PDF points with a top-left origin on the page as shown (page /Rotate applied), with pages numbered from 1. Agents read positions from `page_text`, `paragraphs` and the like, and pass the same units back. The host converts to the page fractions the commands use (`PageMap`).
- Every result that changes a document returns the tab's status (dirty, can undo, can redo) and the pages changed.

### Tools

Grouped by the ribbon. Names are short verbs. Each one is a thin call to an existing command or front-end function. The builder maps all ~95 commands; this is the shape, not the final list.

- **Documents:** `list_tabs`, `open` (path, password), `new_document`, `close` (discard or keep changes, as told), `save` (to its own file, or `path` for Save As), `undo`, `redo`, `status`, `activate_tab`.
- **Reading:** `info` (pages, sizes, rotation, properties, security), `page_text` (lines with boxes, reading order), `search`, `outline`, `links`, `page_image` (page, dpi or width; returned as MCP image content), `go_to` (scrolls the window, so the reader follows along).
- **Comment:** `annotations` (list), `annotate` (highlight, underline, strike, squiggly from a text match or rects; note; text box; shapes; ink; stamp; picture), `annotation_update` (move, resize, style, text), `annotation_remove`.
- **Pages:** `pages_move`, `pages_rotate`, `pages_delete`, `pages_duplicate`, `pages_insert_blank`, `pages_insert_pdf`, `pages_insert_images`, `pages_crop`, `header_footer` (add or remove), `pages_extract`, `split`, `merge`, `images_to_pdf`.
- **Forms and signing:** `fields`, `field_set`, `flatten`, `signatures` (list saved), `sign` (place a saved signature or a PNG).
- **Edit content:** `paragraphs`, `paragraph_set` (text and style), `paragraph_split`, `paragraph_join`, `objects`, `object_set`, `links_page`, `link_set`, `bookmark_edit`, `items`, `items_set`, `fonts`.
- **OCR:** `ocr` (pages, waits for the result or reports progress), `ocr_status`, `ocr_cancel`, `scan_set`.
- **Document:** `protect`, `redact` (mark from text matches or rects; apply), `properties`, `properties_set`, `hidden_data`, `clean`, `compress`, `export` (images at a dpi, or text).
- **Writer:** `writer_new`, `writer_open`, `writer_get`/`writer_set` (ProseMirror JSON), `writer_save`, `writer_export`.

Text-based helpers matter for agents: `annotate` and `redact` accept `{"match": "...", "page": n}` and find the text themselves, so an agent does not have to compute rectangles.

### The reader stays in control

- While an agent is connected, the title bar shows a small "Agent connected" marker; clicking it shows the last calls and a Disconnect button.
- Agent edits are ordinary undo steps; Ctrl+Z works on them.
- `save` to the document's own file and `close` without saving are allowed (the reader asked for full control). Overwriting a file that is *not* open in a tab (Save As onto an existing path, export, split, merge) needs `overwrite: true`, else the call fails.
- A setting, on by default, "Let AI agents control edits" (Settings). Off: the pipe is never opened and the bridge reports that the reader turned it off.
- `open` shows the new tab, like a double-click in Explorer. Other calls never switch the reader's tab or move their view, except `go_to` and `activate_tab`.
- Dialogs never open for agent calls. Anything a dialog would ask (passwords, paths, options) is a tool argument; a missing one is an error naming it.

### Errors and safety

- Every call has a timeout (30 s by default; OCR, compress and export report progress through MCP progress notifications and have none). A timed-out call is cancelled where the command allows it.
- Bad arguments, unknown tabs and pages out of range are tool errors (`isError: true` with a plain message), never panics. Panics inside a call are caught at the host and reported.
- The pipe is created with a DACL for the current user only. Paths are taken as given (the agent runs as the same user), made absolute against the bridge's working directory.

### Testing

- Rust unit tests for argument validation and coordinate conversion.
- `scripts/agent-drive.mjs` (or a `tests/agent/*.json` runner) that starts `edits.exe --mcp` as a client would and runs scenarios: open, read text, highlight a match, move pages, fill a field, edit a paragraph, OCR a scan, redact, save, reopen and check. It runs alongside the UI driver, so one scenario can check the window shows the change.
- Fuzz: random arguments to every tool against corpus files; the app must not crash or hang. Add any file that does to the corpus.
- `edits-bench app` before and after: cold start, first page, scroll, zoom unchanged.
- `tests/close.ps1` (new background thread).

## Calls made by the designer (check these)

- Bridge transport: a named pipe to the app, with the app started by the bridge if needed. The alternative, an HTTP MCP endpoint in the app, needs no bridge, but it can't start the app and it needs a token.
- Most tools run through the front end, so the window never goes out of step; only heavy reads go direct.
- Coordinates in points, top-left origin, rotation applied; pages from 1.
- The setting is on by default; saving to the open file needs no confirmation; overwriting other files needs `overwrite: true`.
- `open` brings its tab to the front; nothing else moves the reader's view unless asked.
- This is its own milestone (M12, "Agent control") after M11, not part of M11.

## Left to the builder

- Whether to use the `rmcp` crate (if a version builds on Rust 1.88 with a permissive licence) or to write the small JSON-RPC layer by hand.
- Final tool names, schemas and the exact grouping, keeping the list readable for an agent (descriptions short, arguments named as in the UI).
- How progress for long calls is reported within MCP's progress notifications.
- The agent marker's look, using the design values in `app.css`.
