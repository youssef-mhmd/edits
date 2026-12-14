# Compare two PDFs (M16) — design

Approved 2026-12-14. First of the PdfCraft imports (PRD 6, item 4).

## Intent

Readers get a new version of a contract, report or form and need to see what changed. edits shows the
changes on the newer document, lists them, and steps through them. Agents get the same list. This is
the first milestone that builds on PdfCraft (`../refs/pdfcraft`, storytold, MIT OR Apache-2.0); later
ones follow in the agreed order: signatures, PDF/A and accessibility, Word export, comments import and
export with the redaction audit, then measuring, form JavaScript, XFA and print layouts.

## What the reader sees

- Document tab → **Compare**. The open document is the newer version; a file dialog picks the older
  one. A **Swap** button in the result turns it the other way round.
- The newer document's own tab shows the changes marked (tabs are one per file, so a second tab of
  the same file is not possible): added words green,
  removed words red (a mark where they were, the removed text in the list and on hover), replaced
  words amber.
- The sidebar shows a numbered list of changes: kind, page, and the old and new text. Clicking one
  goes to it; Previous and Next step through them. The status bar shows how many of each kind.
- Identical text says so. A page with no text (a scan) is named in a notice: compare needs text, so
  recognise the scan first.
- The marks are on screen only. Nothing is written into either file.
- Close in the Changes panel ends the comparison; so do closing the tab and changing its pages. Swap
  opens the older file in its own tab, as Open would, and moves the comparison there.

## Rules

- Words come from edits' own text (`page_text`, reading order rebuilt by `reading.rs`), so Arabic and
  mixed lines compare by real words in logical order. Words are compared after the search
  normalisation that ignores tatweel (`text.rs`); marks and case count.
- The diff is `pdfcraft-compare` (Myers, words with page and box, grouped into inserted, deleted and
  replaced changes). It has no dependencies, so none of PdfCraft's object layer comes in.
- The work runs off the interface thread, with progress for long files; the interface never waits.
- Nothing loads until the reader compares: start-up and first page unchanged (`edits-bench app`).

## Agents

Tool `compare` (`old`, `new`: tabs or paths, silent opens allowed) answers with the changes (kind,
page, old and new text, boxes in points, top-left origin, pages from 1) and the counts. Reading only;
`long` for large files.

## Approaches

1. **pdfcraft-compare over edits' own words (chosen).** Small, no new PDF layer, Arabic right because
   edits' reader supplies the words.
2. PdfCraft's full stack (its `engine` session, `cos`, its own text extraction): brings PdfCraft's
   object layer and the craft-libs revision clash with WordCraft's krilla patch, and its text order is
   not edits' for Arabic. Not for a feature that needs only words.
3. Write the diff in edits: the same algorithm again, with nothing gained over taking PdfCraft's.

## Constraints

- No GPL or AGPL (PRD 10.1); `cargo deny check licenses` passes. `pdfcraft-compare` is a git
  dependency pinned by revision, never copied in.
- Speed gates (PRD 7) unchanged; the diff adds nothing to start-up.
- Malformed PDFs must not crash or hang a comparison.

## Left to the builder

The command and event names, how the second document is opened (an engine document with no tab, as
agents' silent opens), the overlay in `viewer.ts`, the sidebar list, the UI and agent scenarios, and
a check in `edits-bench` (pairs of files with known changes: counts, kinds, pages, time per page).
