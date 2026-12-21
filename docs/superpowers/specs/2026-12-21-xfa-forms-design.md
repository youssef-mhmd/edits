# M25 "Template": XFA forms — design

Date: 2026-12-21. Milestone: docs/milestones.md, M25. Crate: `pdfcraft-xfa` (`../refs/pdfcraft/crates/xfa`, MIT OR Apache-2.0) at the rev the workspace pins (80acbd07), a git dependency like the other PdfCraft crates, never copied into the tree. It depends on `craft-xfa` at craft-libs 9888a585 (as `pdfcraft-export`'s craft-libs crates do, M21) and on `pdfcraft-cos`, `pdfcraft-fonts` and `pdfcraft-model`; M17 found it builds against the workspace's craft-libs patch.

## Intent

Many government and bank forms are dynamic XFA forms: a PDF shell holding an XML template that only Adobe's apps lay out. Every other reader, edits included, shows one page saying the form needs Adobe Reader. M25 lays the template out as ordinary pages and fields so the form can be read, filled and saved in edits like any other form.

## What the reader sees

- Opening a dynamic XFA form: the form's placeholder page shows briefly, then the tab shows the converted form, with a notice: "Converted from an XFA form. Saving writes a new file." (English and Arabic). The original file is never changed.
- The converted tab fills, undoes, recovers after a crash and takes agent calls like any PDF tab: it is an ordinary PDF on disk.
- Save on a converted tab is always Save As, suggesting "<name> (converted).pdf" beside the original. Choosing the original's own path asks first ("Replace the XFA form with the converted copy? Adobe's apps will no longer lay it out."). Once saved, the tab is that file and the notice goes.
- A form that can't be converted (damaged template, too large, nothing laid out) stays on its own pages with a notice saying why; never a crash or a hang.
- PdfCraft's warnings (things approximated or left out) are kept and shown in the notice's details.

## Goals

- Dynamic XFA forms (`pdfcraft_xfa::is_dynamic`: `/NeedsRendering`, no fields of their own, or `dynamicRender required` and unsigned) are converted on open into a copy: laid-out pages, AcroForm fields holding the datasets' values.
- **The copy is a plain AcroForm (approach (a), chosen).** The XFA is taken out (`pdfcraft_xfa::strip`: packets, `/NeedsRendering`, PdfCraft's private keys), so every reader, Acrobat included, shows the same pages and fields. This matches what edits already does with static XFA forms: the first field change drops `/XFA` (`session/fields.rs`, `field_objects`).
- Fields fill and save with edits' own form code (M5): the copy goes through the ordinary `open_doc`, session and `forms.rs` path; nothing XFA-specific after conversion.
- Filled fields in the copy have appearances drawn by edits' own appearance code (as flattening does for fields with no appearance), so other readers show their values, Arabic included. PdfCraft leaves widget appearances empty.
- **Arabic and other non-Latin text.** PdfCraft writes the template's printed text (captions, draws) in the standard 14 fonts with WinAnsi, so Arabic would be lost. edits lays the form out itself with PdfCraft's public steps (`parse`, `linked_images::resolve`, `parse_datasets`, `overrides`, `apply_overrides`, `layout::layout_with_overrides`, `pdf::write_form`, as `render_into` does), takes out of the laid-out `Form` the text spans WinAnsi can't encode, and draws those lines itself with `edits_text` (rustybuzz shaping, bidi, Plex or the installed family): each line at PdfCraft's baseline, starting at its first span's x for left-to-right text and ending at the line's right end for right-to-left text, in the span's size and colour. Line breaks stay where PdfCraft put them (its widths are Helvetica's).
- Protected forms: the copy is opened with the session's password and written encrypted with the same security, or refused with a notice if it can't be; never written unencrypted.
- Agents: `open` of a dynamic XFA form opens the converted copy (tabs and `silent` documents alike) and answers with `converted: true`, `original` (the XFA file's path) and `xfa_warnings`. `save` on a converted tab needs `path` (no save over the original unless `path` names it and `overwrite` is true).
- `edits-bench xfa-fixtures` and `xfa-check`; UI scenario `tests/ui/xfa.json`; agent scenario `tests/agent/xfa.json`. English and Arabic interface text. NOTICE credits `pdfcraft-xfa`.

## Non-goals

- XFA scripts (JavaScript in XFA's object model, FormCalc): not run. Calculated fields show what the data holds; `pdfcraft-js`'s XFA model is left for later.
- Keeping the form dynamic in Acrobat (approach (b), not chosen): no datasets written back, no repeating rows added after conversion.
- Static XFA forms (fw4, i-9: fields of their own): unchanged.
- Signed dynamic forms: left as they are (PdfCraft does not lay them out; laying out would break the signature).
- Arabic line breaking and widths by real metrics: PdfCraft measures with Helvetica.
- Barcodes as bars, `usehref` to other files, `keep` and `subformSet` (PdfCraft's own gaps).

## Anti-goals

- Changing or overwriting the original file without asking.
- A damaged or hostile template crashing, hanging or swallowing memory in the app.
- Any cost to opening a file that is not a dynamic XFA form, or to `edits-bench core` and `app`.
- Writing a protected file's objects unencrypted.

## Constraints

- Speed: detection must not delay the first page. The launch file is pre-opened by the engine before the front end runs; the check runs after the first page, from edits' own reader (catalog `/AcroForm /XFA`, `/NeedsRendering`, fields), and only XFA files go further.
- Conversion runs off the interface thread, in a child process (the app's exe with a new flag, as render and script workers do, with a time and memory watchdog), because a hostile template can still cost PdfCraft time and memory within its budgets: 64 MB packets, a growth budget of 4× and up to `MAX_PAGES`. The child writes the copy; the app opens it.
- The copy lives in `<data dir>/xfa/`, named by a hash of the original's path, size and modified time, and is reused when it exists, so crash recovery (keyed by path, checked by size and time) finds its session again. Copies are removed when their tab closes and stale ones on start.
- No PdfCraft code copied; edits' reader and session stay the source of truth after conversion.
- `cargo deny check licenses`; `edits-bench core` and `app` before and after; exe size before and after.

## Approaches

- **(a) Plain AcroForm copy, XFA stripped (chosen).** One look in every reader; matches edits' existing rule for static XFA forms; the copy is just a PDF afterwards. Cost: in Acrobat the copy is no longer dynamic.
- **(b) Keep the XFA and write the datasets on save.** Acrobat keeps its own dynamic form with the values; other readers show edits' pages. Cost: a second save path for these files in `fields.rs`, two different looks of one file, and edits' pages are not what Acrobat users see. Not chosen.
- **(c) Lay the form out in memory only, as an overlay of the original.** No copy on disk, but saving would still need one, and every session path (recovery, agents, reopen after save) would need an XFA case. Ruled out.

## Checks

- `edits-bench xfa-fixtures` writes to `corpus/files/xfa`, from `pdfcraft_xfa::fixtures` and templates written by the bench: a dynamic form with text, date, check, radio, choice and signature fields and data; a repeating table across pages; an Arabic form (Arabic captions, right-to-left paragraphs, Arabic data); a static XFA form; a protected dynamic form; damaged ones (truncated XML, no template, deep nesting, huge packet, a template that lays out to nothing).
- Real forms: public dynamic XFA forms downloaded by hand into `corpus/files/xfa/real` (government forms that show the "Adobe Reader" page elsewhere), at least three.
- `edits-bench xfa-check`: each file in its own process. Dynamic forms convert; pages and field count as PdfCraft reports; edits' reader opens the copy and lists the fields with the data's values; a field filled through `Session::set_fields`, saved and reopened keeps its value; the copy has no `/XFA`; PDFium draws the filled value; Arabic fixture: the caption's words are in the copy's page text (edits' text reading) in logical order. Static forms are not converted; damaged ones are refused cleanly; none crash or hang. Then the whole corpus: every file either converts, is not XFA, or is refused cleanly.
- UI `tests/ui/xfa.json` (on the fixture): notice shown, fields filled, Save goes to Save As, the original unchanged. Agent `tests/agent/xfa.json`: `open` answers `converted`, `field_set`, `save` with `path`, the original unchanged.

## Left to the builder

- How the Arabic lines are written into the copy (into the cos document before `write_full`, or as an edits update on the written bytes), and which installed family stands for the template's font.
- How the front end swaps the tab from the original to the copy (`replaceViewer` or a fresh open) and keeps the original's path for Save As and the recent list (the recent list keeps the original).
- The child process's flag name, limits and wire format.
