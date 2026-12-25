<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/lockup-white.svg">
    <img src="brand/lockup.svg" alt="edits" width="320">
  </picture>
</p>

<p align="center">
  <strong>Read, mark up and really edit PDFs. In Arabic and English.</strong><br>
  A fast desktop PDF reader and editor for Windows. Offline, open source, and built
  so that Arabic text is read, searched and written the right way.
</p>

<p align="center">
  <a href="https://github.com/youssef-mhmd/edits/releases/latest">Download</a> ·
  <a href="#features">Features</a> ·
  <a href="#how-to-use-it">How to use it</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#development">Development</a>
</p>

---

## What is edits?

edits is a PDF reader that opens big files at once and an editor that changes
what is really on the page. Click a paragraph and type: the new text stays in
the file's own font where it can, and you see the saved result while you type.

Arabic is a first language, not an add-on. Search and copy read Arabic lines in
the right order, new Arabic text is always shaped, and the whole interface comes
in Arabic as well as English.

Everything runs on your computer, OCR included. Nothing is uploaded.

<p align="center">
  <img src="docs/site/screenshot.png" alt="edits with a document open" width="820">
</p>

## Features

| | |
|---|---|
| **Fast reading** | Large files open at once. Pages are drawn in sharp tiles, and heavy pages are drawn in background processes, so scrolling and zooming never wait. |
| **Arabic first** | Search, copy and select read Arabic in reading order, with diacritics, ligatures and mixed Arabic and English lines. |
| **Edit text in place** | Change any paragraph. The file's own font is kept where it can draw your text, Arabic included. Bold, italic, underline, font, size, colour, superscript and subscript. |
| **Comment** | Highlight, underline, strike out, notes, text boxes, stamps, shapes, ink, and measuring with real scales. Import and export comments as XFDF. |
| **Pages** | Reorder, rotate, delete, copy, insert, split and merge. Headers, footers and page numbers. Pictures, shapes, tables, links and bookmarks. |
| **Forms and signatures** | Fill forms, including forms with scripts and XFA forms. Sign with a drawn signature or with a certificate (PAdES), and check signatures. |
| **OCR** | Recognise Arabic and English scans on your computer. The text becomes searchable and can be corrected with Edit text. |
| **Document tools** | Password protection, real redaction with an audit, remove hidden data, compress, compare two versions, PDF/A and accessibility checks. |
| **Export** | Word, HTML, RTF, Markdown, text, PNG and JPEG. Print booklets, posters and several pages per sheet. |
| **Write** | Write new Arabic and English documents with a live page preview, and open and edit Word (.docx) files. |
| **AI agents** | Claude Code and other MCP clients can read, comment, fill, edit and organise in the window you see, with every change in your undo history. |
| **Desktop-native** | English and Arabic interface, Paper and Graphite themes, a ribbon that fits any width, a command palette (<kbd>Ctrl</kbd>+<kbd>K</kbd>) and updates from GitHub. |

## Install

1. Open the [Releases page](https://github.com/youssef-mhmd/edits/releases/latest).
2. Download `edits_0.1.0_x64-setup.exe` and run it.
3. Open a PDF from the start page, by dropping it on the window, or with
   **Open with** in Explorer.

> edits is not signed with a paid certificate yet, so Windows SmartScreen may
> say "Windows protected your PC" the first time. Click **More info**, then
> **Run anyway**. Only download edits from its GitHub releases page.

## How to use it

1. **Open a file.** <kbd>Ctrl</kbd>+<kbd>O</kbd>, drop it on the window, or pick
   one from the start page. Each file opens in its own tab.
2. **Read.** Scroll, or zoom with <kbd>Ctrl</kbd>+wheel. <kbd>Ctrl</kbd>+<kbd>F</kbd>
   finds text, <kbd>Ctrl</kbd>+<kbd>G</kbd> goes to a page and <kbd>F4</kbd> shows
   pages and bookmarks.
3. **Comment.** Choose a tool on the **Comment** tab, such as Highlight, and
   select text. The tool stays on until you press <kbd>Esc</kbd>.
4. **Edit.** Choose **Edit text** on the **Home** tab and click a paragraph. Type,
   and format a selection from the **Format** tab. <kbd>Esc</kbd> puts it back.
5. **Save.** <kbd>Ctrl</kbd>+<kbd>S</kbd>. <kbd>Ctrl</kbd>+<kbd>Z</kbd> takes back
   any change until then, and an unsaved file comes back after a crash.

Every command is also in the command palette: press <kbd>Ctrl</kbd>+<kbd>K</kbd> and
type its name. The [user guide](docs/user-guide.md) covers each feature.

### Use edits from an AI agent

To let Claude Code use edits, run once:

```powershell
claude mcp add edits -- "C:\Program Files\edits\edits.exe" --mcp
```

The agent works in the window you see. A marker in the title bar shows when one is
connected, and Settings can turn agents off.

## How it works

```
 your PDF ──▶ edits-core ──▶ PDFium render thread ──▶ tiles ──▶ the window
              (Rust)          + worker processes      (shared     (Svelte)
                                                       memory)
                 ▲
 your edits ──▶ edits-edit ── incremental update (what you see is what is saved)
```

- **The window never waits on PDFium.** Every page is drawn on one render thread
  with priorities and cancelling. Slow pages go to worker processes, so a damaged
  or very heavy file cannot freeze or crash the app.
- **What you see is what is saved.** Each change rebuilds the file's incremental
  update, and the page is drawn from it. Saving appends that update, so the rest
  of the file is left exactly as it was.
- **Arabic text** is rebuilt from glyph positions for search and copy, and new
  text is shaped with rustybuzz and kept in logical order.
- **Edited paragraphs** are written in the file's own font where it has the
  letters. Missing letters come from the closest installed font, one by one.

## Privacy

No accounts, no telemetry, no analytics. edits connects only to **GitHub**, to
check for its own updates, and you can turn that off in Settings.

Fonts, OCR models and icons are bundled with the app. Your files, settings,
signatures and crash-recovery copies stay on your computer.

## Not supported (yet)

- macOS and Linux. edits runs on Windows 10 and 11 (x64).
- OCR in languages other than Arabic and English.
- Editing text in Hebrew, Greek, Cyrillic or Indic scripts with the file's own font.
- Footnotes and tables of contents in the writer.

## Development

Built with Rust, [Tauri 2](https://tauri.app), Svelte 5 and TypeScript.

**Prerequisites:** Windows 10/11 x64, Rust (stable, MSVC, ≥ 1.95), Node.js 22+,
and the WebView2 runtime (included in Windows 11).

```powershell
./scripts/fetch-pdfium.ps1        # once: the pinned PDFium build into vendor/
./scripts/fetch-ocr.ps1           # once: ONNX Runtime and the OCR models
npm ci
npx tauri dev                     # run the app in development

cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace            # Rust tests
npm run lint; npm run check       # ESLint, Prettier and svelte-check
cargo deny check licenses         # no GPL or AGPL dependencies

npx tauri build --no-bundle       # release exe: target/release/edits.exe
target/release/edits-bench        # lists the benchmarks and corpus checks
node scripts/ui-drive.mjs FILE tests/ui/navigation.json OUTDIR   # drive the real app
```

Speed comes first: `edits-bench core` and `edits-bench app` check the targets in
the [PRD](docs/PRD.md) before and after any change to rendering or the viewer.

Releases: push a `v*` tag. `.github/workflows/release.yml` builds the installer and
the updater's `latest.json`, with that version's text from
[docs/release-notes.md](docs/release-notes.md).

### Project layout

| Path | What's there |
|---|---|
| `crates/edits-core` | PDFium wrapper, render thread, priority queue, render worker processes, page text and search. |
| `crates/edits-edit` | Its own PDF reader and incremental-update writer, annotations, undo, the content model and text editing. |
| `crates/edits-text` | Shaping, bidi, line layout and font embedding. |
| `crates/edits-ocr` | Arabic and English OCR. |
| `crates/edits-craft` | Signatures, PDF/A, accessibility, export, data exchange, form scripts, XFA and print layouts. |
| `crates/edits-writer` | The document writer, on Typst. |
| `crates/edits-docx` | Word documents. |
| `crates/edits-compare` | Comparing two files. |
| `crates/edits-bench` | Benchmarks, corpus generator and corpus checks. |
| `src-tauri/` | The desktop shell: commands, tile transport, agent bridge and updates. |
| `ui/` | The Svelte interface; `ui/src/viewer.ts` is the page view. |
| `docs/` | [Product requirements](docs/PRD.md), [milestones](docs/milestones.md), [user guide](docs/user-guide.md), [release notes](docs/release-notes.md). |
| `brand/` | Symbol, lockups, app and file icons ([brand guide](docs/brand.md)). |

Contributor rules are in [`CLAUDE.md`](CLAUDE.md).

## Legal

edits is licensed under [Apache-2.0](LICENSE). Third-party notices are in
[NOTICE](NOTICE) and [licenses/](licenses/). It has no GPL or AGPL dependencies.

## Credits

- [PDFium](https://pdfium.googlesource.com/pdfium/) draws the pages (BSD-3-Clause,
  Apache-2.0), through [pdfium-render](https://github.com/ajrcarey/pdfium-render).
- [IBM Plex Sans Arabic](https://github.com/IBM/plex) is the interface font and
  the fallback for written text (SIL Open Font License 1.1).
- [rustybuzz](https://github.com/RazrFalcon/rustybuzz) shapes text.
- [Typst](https://typst.app) lays out the writer's documents.
- WordCraft and PdfCraft libraries read and lay out Word files and do signatures,
  PDF/A, accessibility, export, data exchange, forms and print layouts.
- English OCR is a port of [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)
  PP-OCRv5, run with [ONNX Runtime](https://onnxruntime.ai). Arabic OCR is a port
  of arabic-ocr.
- [boa](https://github.com/boa-dev/boa) runs form scripts.
